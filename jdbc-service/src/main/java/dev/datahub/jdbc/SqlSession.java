package dev.datahub.jdbc;

import static dev.datahub.jdbc.ColumnRules.require;

import com.fasterxml.jackson.databind.*;

import java.io.*;
import java.sql.*;
import java.util.*;

/** 一个查询标签独占一个有生命周期的连接。关闭管道或协议异常均不能隐式提交。 */
public final class SqlSession {
    private static final ObjectMapper JSON = new ObjectMapper();

    private record Preview(String sql, WriteStatement operation, List<String> versions) {}

    private final List<Savepoint> points = new ArrayList<>();
    private Object savepoint(String action, String index) throws SQLException {
        require(manual && pending == null, "请先结束预览并开启事务");
        if (action.equals("mark")) {
            require(points.size() < 32, "最多 32 个保存点");
            points.add(db.setSavepoint("opshub_" + (points.size() + 1)));
        } else {
            require(index.matches("[1-9][0-9]?") && Integer.parseInt(index) <= points.size(), "保存点失效");
            int n = Integer.parseInt(index);
            db.rollback(points.get(n - 1));
            points.subList(n, points.size()).clear();
        }
        return Map.of("points", points.size());
    }
    private Preview pending;
    private final Connection db;
    private final Target target;
    private final boolean manual;

    private SqlSession(Connection db, Target target, boolean manual) {
        this.db = db;
        this.target = target;
        this.manual = manual;
    }

    private PreparedStatement cursor;
    private ResultSet result;
    private List<String> originals;

    private void closeCursor() throws SQLException {
        if (cursor != null) cursor.close();
        cursor = null;
        result = null;
        originals = null;
    }

    private Object readPage(String query) throws SQLException {
        require(result != null, "查询已结束，请重新运行");
        var page = Queries.page(db, target, query, result, query == null);
        if (query != null) {
            originals = new ArrayList<>();
            if (page.get("originals") instanceof List<?> names)
                for (Object name : names) originals.add(Objects.toString(name, ""));
        } else page.put("originals", originals);
        if (!Boolean.TRUE.equals(page.get("more"))) closeCursor();
        return page;
    }

    // PostgreSQL 语句出错后需要先恢复事务。单独的内部保存点只撤销失败语句，
    // 保留用户建立保存点之后已经成功的写入，局部回滚仍由用户确认。
    private Object perform(JsonNode request) throws SQLException {
        String action = request.path("action").asText();
        if (!manual || points.isEmpty() || !Set.of("query", "preview", "apply").contains(action))
            return step(request);
        closeCursor();
        var guard = db.setSavepoint("opshub_statement");
        try {
            return step(request);
        } catch (SQLException | IllegalArgumentException ex) {
            closeCursor();
            pending = null;
            db.rollback(guard);
            return Map.of("recovered", true);
        } finally {
            db.releaseSavepoint(guard);
        }
    }

    private Object step(JsonNode req) throws SQLException {
        String action = req.path("action").asText(), sql = req.path("sql").asText().strip();
        if (!action.equals("next")) closeCursor();
        switch (action) {
            case "mark", "rewind": return savepoint(action, sql);
            case "begin":
                return Map.of("manual", true);
            case "rollback":
                db.rollback();
                return Map.of("rolledBack", true);
            case "commit":
                db.commit();
                return Map.of("committed", true);
            case "discard":
                pending = null;
                return Map.of("discarded", true);
            case "next":
                return readPage(null);
            case "stream":
            case "query":
                String query = Queries.checkedSelect(sql);
                cursor = db.prepareStatement(query, ResultSet.TYPE_FORWARD_ONLY, ResultSet.CONCUR_READ_ONLY);
                cursor.setFetchSize(500);
                cursor.setQueryTimeout(15);
                result = cursor.executeQuery();
                return readPage(query);
            case "preview":
                {
                    if (sql.endsWith(";")) sql = sql.substring(0, sql.length() - 1).strip();
                    var op = WriteStatement.parse(target, sql, db);
                    require(!manual || !op.ddl(), "结构变更请在结束手动事务后单独执行");
                    var versions = op.versions(db, false);
                    pending = new Preview(op.qualified(), op, versions);
                    return Map.of(
                            "verb",
                            op.verb(),
                            "table",
                            op.table().sqlName(),
                            "rows",
                            versions.size(),
                            "ddl",
                            op.ddl());
                }
            case "apply":
                {
                    var plan = pending;
                    pending = null;
                    require(plan != null, "请重新预览");
                    var op = plan.operation;
                    require(op.versions(db, true).equals(plan.versions), "目标记录已变化，请重新预览");
                    try (var st = db.createStatement()) {
                        st.setQueryTimeout(20);
                        int count = st.executeUpdate(plan.sql);
                        require(op.ddl() || count == plan.versions.size(), "实际行数与预览不符，已回滚");
                        if (!manual) db.commit();
                        return Map.of("written", count, "manual", manual);
                    }
                }
            default:
                throw new IllegalArgumentException("未知事务操作");
        }
    }

    public static void main(String[] args) throws IOException {
        var out = System.out;
        System.setOut(new PrintStream(OutputStream.nullOutputStream()));
        try (var input =
                new BufferedReader(
                        new InputStreamReader(
                                System.in, java.nio.charset.StandardCharsets.UTF_8))) {
            var init = JSON.readTree(input.readLine());
            var target = Target.parse(init.get("profile"));
            if (init.hasNonNull("driverClass")) Class.forName(init.get("driverClass").asText());
            try (var db = target.connect(init.path("password").asText(), true)) {
                if (init.path("stream").asBoolean()) db.setReadOnly(true);
                db.setTransactionIsolation(Connection.TRANSACTION_READ_COMMITTED);
                db.setAutoCommit(false);
                var session = new SqlSession(db, target, init.path("manual").asBoolean());
                try {
                    for (String line; (line = input.readLine()) != null; ) {
                        var request = JSON.readTree(line);
                        var answer = session.perform(request);
                        out.println(JSON.writeValueAsString(answer));
                        out.flush();
                        if (out.checkError()) break;
                    }
                } finally {
                    session.closeCursor();
                    db.rollback();
                }
            }
        } catch (IllegalArgumentException ex) {
            out.println(JSON.writeValueAsString(Map.of("error", ex.getMessage())));
        } catch (Exception ex) {
            out.println("{\"error\":\"执行失败，连接已释放。请检查语法、约束、权限和提交状态\"}");
        }
    }
}
