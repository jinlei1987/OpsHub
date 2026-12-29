package dev.datahub.jdbc;

import static dev.datahub.jdbc.ColumnRules.require;

import com.fasterxml.jackson.databind.JsonNode;

import java.math.BigDecimal;
import java.sql.*;
import java.util.*;

final class Browse {
    // 仅由表标签调用，SQL 由目录字段和绑定参数生成，不改写查询编辑器的内容。
    // 只用主键做参数化定位，返回版本供既有批量编辑流程再次核对。
    static Map<String,Object> matches(Connection db,Target target,JsonNode req) throws SQLException {
        db.setReadOnly(true);
        var t = Table.parse(target, req.path("object").asText());
        t.verify(db,true);
        var fields = ColumnInfo.describe(db,t);
        var keys = fields.stream().filter(ColumnInfo::primary).toList();
        var input = req.path("keys");
        require(!keys.isEmpty() && fields.size()<=128 && input.isArray() && input.size()<=100
                && keys.stream().noneMatch(k->ColumnInfo.sensitive(k.name())), "需要可核对的主键，每批最多 100 行");
        var where = String.join(" AND ", keys.stream().map(k -> t.quote(k.name())+" = ?").toList());
        var rows = new ArrayList<List<String>>();
        var versions = new ArrayList<String>();
        var indices = new ArrayList<Integer>();
        int bytes = 0;
        try (var ps = db.prepareStatement("SELECT * FROM "+t.sqlName()+" WHERE "+where+" LIMIT 2")) {
            ps.setQueryTimeout(8);
            for (int i=0;i<input.size();i++) {
                for (int j=0;j<keys.size();j++) {
                    var key = keys.get(j);
                    var value = input.get(i).path(key.name());
                    require(value.isTextual(),"主键不完整");
                    RowEdit.bind(ps,j+1,key,value.asText(),t.mysql());
                }
                try (var rs = ps.executeQuery()) {
                    if (!rs.next()) continue;
                    var row = new ArrayList<String>();
                    require(rs.getMetaData().getColumnCount()==fields.size(),"表结构已变化");
                    for (int j=1;j<=fields.size();j++) {
                        require(fields.get(j-1).name().equals(rs.getMetaData().getColumnLabel(j)),"字段顺序已变化");
                        String v=rs.getString(j);
                        bytes+=v==null?0:v.length();
                        require(bytes<=1000000,"原记录过大，请缩小导入范围");
                        row.add(v);
                    }
                    require(!rs.next(),"主键定位不唯一");
                    indices.add(i);
                    versions.add(TableEdit.version(row));
                    rows.add(row);
                }
            }
        }
        return Map.of("columns",fields.stream().map(ColumnInfo::name).toList(),"rows",rows,
                      "indices",indices,"versions",versions);
    }

    static Map<String, Object> page(Connection db, Target target, JsonNode req)
            throws SQLException {
        String object = req.path("object").asText();
        Table t = Table.parse(target, object);
        db.setReadOnly(true);
        List<ColumnInfo> fields = ColumnInfo.describe(db, t);
        require(!fields.isEmpty() && fields.size() <= 128, "无法读取字段或列数超限");
        int page = req.path("page").asInt(), size = req.path("size").asInt();
        require(page >= 1 && page <= 10000000 && size >= 1 && size <= 500, "分页参数无效");
        var clauses = new ArrayList<String>();
        var args = new ArrayList<Object>();
        for (JsonNode filter : req.path("filters")) {
            require(clauses.size() < 16, "最多 16 个条件");
            var f = TableEdit.find(fields, filter.path("col").asText());
            require(!ColumnInfo.sensitive(f.name()), "敏感字段不支持筛选");
            String col = t.quote(f.name()),
                    op = filter.path("op").asText(),
                    value = filter.path("value").asText();
            if (op.equals("null") || op.equals("notnull")) {
                clauses.add(col + (op.equals("null") ? " IS NULL" : " IS NOT NULL"));
                continue;
            }
            require(value.length() <= 2048, "条件过长");
            if (op.equals("contains")) {
                String cast = "CAST(" + col + " AS " + (t.mysql() ? "CHAR" : "TEXT") + ")";
                clauses.add("LOWER(" + cast + ") LIKE LOWER(?) ESCAPE '!'");
                args.add(
                        "%" + value.replace("!", "!!").replace("%", "!%").replace("_", "!_") + "%");
            } else {
                require(Set.of("=", "<>", "<", ">", "<=", ">=").contains(op), "未知比较方式");
                clauses.add(col + " " + op + " ?");
                try {
                    if (f.base()
                            .matches(
                                    "(?i)int|integer|smallint|bigint|tinyint|mediumint|real|float|double.*|numeric|decimal"))
                        args.add(new BigDecimal(value));
                    else if (f.base().equalsIgnoreCase("date"))
                        args.add(java.sql.Date.valueOf(value));
                    else if (f.base().startsWith("timestamp") || f.base().equals("datetime"))
                        args.add(Timestamp.valueOf(value));
                    else if (f.base().equals("boolean")) {
                        require(value.matches("(?i)true|false"), "请输入布尔值");
                        args.add(Boolean.valueOf(value));
                    } else args.add(value);
                } catch (IllegalArgumentException e) {
                    throw new IllegalArgumentException("比较值与字段类型不匹配");
                }
            }
        }
        String from =
                " FROM "
                        + t.sqlName()
                        + (clauses.isEmpty()
                                ? ""
                                : " WHERE "
                                        + String.join(
                                                req.path("any").asBoolean() ? " OR " : " AND ",
                                                clauses));
        Map<String, String> order = new LinkedHashMap<>();
        for (JsonNode sort : req.path("sorts")) {
            int i = sort.path("j").asInt(-1);
            require(i >= 0 && i < fields.size() && order.size() < 16, "排序列无效");
            order.put(
                    t.quote(fields.get(i).name()),
                    sort.path("desc").asBoolean() ? " DESC" : " ASC");
        }
        for (var f : fields) if (f.primary()) order.putIfAbsent(t.quote(f.name()), " ASC");
        var keys = new ArrayList<String>();
        order.forEach((k, v) -> keys.add(k + v));
        String sql =
                "SELECT *"
                        + from
                        + (order.isEmpty() ? "" : " ORDER BY " + String.join(",", keys))
                        + " LIMIT "
                        + (size + 1)
                        + " OFFSET "
                        + ((long) (page - 1) * size);
        Map<String, Object> result;
        try (var st = prepare(db, sql, args);
                var rs = st.executeQuery()) {
            result = Queries.read(db, target, sql, rs);
        }
        @SuppressWarnings("unchecked")
        var rows = (List<List<String>>) result.get("rows");
        if (rows.size() > size) {
            rows.remove(size);
            result.put("more", true);
        }
        boolean stable = fields.stream().anyMatch(ColumnInfo::primary);
        result.put("stable", stable);
        if (fields.stream().map(ColumnInfo::name).toList().equals(result.get("columns"))) {
            result.put("fields", fields);
            result.put("object", object);
            result.put(
                    "comments",
                    fields.stream().map(f -> Objects.toString(f.comment(), "")).toList());
            try {
                t.verify(db, true);
                result.put("design", true);
                if (stable) {
                    result.put("versions", rows.stream().map(TableEdit::version).toList());
                    result.put(
                            "insertable",
                            fields.stream()
                                    .filter(ColumnInfo::insertable)
                                    .map(ColumnInfo::name)
                                    .toList());
                }
            } catch (IllegalArgumentException | SQLException e) {
                result.put("design", false);
            }
        }
        if (req.path("count").asBoolean()) {
            try (var st = prepare(db, "SELECT COUNT(*)" + from, args);
                    var rs = st.executeQuery()) {
                if (rs.next()) result.put("total", rs.getLong(1));
            }
        }
        return result;
    }

    private static PreparedStatement prepare(Connection db, String sql, List<Object> args)
            throws SQLException {
        var st = db.prepareStatement(sql);
        try {
            st.setQueryTimeout(10);
            for (int i = 0; i < args.size(); i++) st.setObject(i + 1, args.get(i));
            return st;
        } catch (SQLException e) {
            st.close();
            throw e;
        }
    }

    private static Map<String, Object> oracleFields(Connection db, String object) throws SQLException {
        int dot = object.indexOf('.');
        if (dot < 1 || dot == object.length() - 1)
            throw new IllegalArgumentException("请指定 Oracle 模式和对象名");
        String owner = object.substring(0, dot), table = object.substring(dot + 1);
        var md = db.getMetaData();
        var keys = new HashSet<String>();
        try (var pk = md.getPrimaryKeys(null, owner, table)) {
            while (pk.next()) keys.add(pk.getString("COLUMN_NAME"));
        }
        var fields = new ArrayList<ColumnInfo>();
        try (var rs = md.getColumns(null, owner, table, "%")) {
            while (rs.next()) {
                if (!owner.equals(rs.getString("TABLE_SCHEM"))
                        || !table.equals(rs.getString("TABLE_NAME"))) continue;
                String name = rs.getString("COLUMN_NAME"), type = rs.getString("TYPE_NAME");
                fields.add(new ColumnInfo(name, type, type, rs.getString("REMARKS"),
                        keys.contains(name), rs.getInt("NULLABLE") != DatabaseMetaData.columnNoNulls,
                        false, false));
            }
        }
        if (fields.isEmpty()) throw new IllegalArgumentException("没有可见字段，请刷新目录或检查权限");
        return Map.of("fields", fields, "indexes", List.of(), "references", List.of(), "ddl", "");
    }

    static Map<String, Object> metadata(Connection db, Target target, String object)
            throws SQLException {
        if (target.kind().equals("oracle")) return oracleFields(db, object);
        var t = Table.parse(target, object);
        db.setReadOnly(true);
        String schema = t.mysql() ? null : t.schema(),
                catalog = t.mysql() ? t.schema() : db.getCatalog();
        var md = db.getMetaData();
        var indexes = new ArrayList<String>();
        var refs = new ArrayList<String>();
        var related = new LinkedHashSet<String>();
        try (var rs = md.getIndexInfo(catalog, schema, t.name(), false, false)) {
            while (rs.next())
                if (rs.getString("INDEX_NAME") != null)
                    indexes.add(
                            rs.getString("INDEX_NAME")
                                    + (rs.getBoolean("NON_UNIQUE") ? "" : " · 唯一")
                                    + " · "
                                    + rs.getInt("ORDINAL_POSITION")
                                    + " · "
                                    + rs.getString("COLUMN_NAME")
                                    + " "
                                    + Objects.toString(rs.getString("ASC_OR_DESC"), ""));
        }
        for (boolean incoming : List.of(false, true))
            try (var rs =
                    incoming
                            ? md.getExportedKeys(catalog, schema, t.name())
                            : md.getImportedKeys(catalog, schema, t.name())) {
                while (rs.next()) {
                    var prefix = incoming ? "FKTABLE_" : "PKTABLE_";
                    related.add(
                            (t.mysql() ? "" : rs.getString(prefix + "SCHEM") + ".")
                                    + rs.getString(prefix + "NAME"));
                    refs.add(
                            rs.getString("FK_NAME")
                                    + " · "
                                    + rs.getString("FKTABLE_NAME")
                                    + "."
                                    + rs.getString("FKCOLUMN_NAME")
                                    + " → "
                                    + rs.getString("PKTABLE_NAME")
                                    + "."
                                    + rs.getString("PKCOLUMN_NAME")
                                    + " · 更新 "
                                    + rule(rs.getInt("UPDATE_RULE"))
                                    + " · 删除 "
                                    + rule(rs.getInt("DELETE_RULE")));
                }
            }
        String ddl = "";
        if (t.mysql())
            try (var st = db.createStatement();
                    var rs = st.executeQuery("SHOW CREATE TABLE " + t.sqlName())) {
                if (rs.next()) ddl = rs.getString(2);
            }
        var fields = ColumnInfo.describe(db, t);
        if (fields.stream()
                        .anyMatch(
                                f ->
                                        ColumnInfo.sensitive(f.name())
                                                || ColumnInfo.masked(f.comment()))
                || ColumnInfo.masked(ddl)) ddl = "";
        var checks = new ArrayList<String>();
        var options = new ArrayList<String>();
        String checkQuery =
                t.mysql()
                        ? """
SELECT CONCAT(tc.constraint_name, ': ', cc.check_clause)
FROM information_schema.table_constraints tc JOIN information_schema.check_constraints cc
USING (constraint_schema,constraint_name)
WHERE tc.table_schema=? AND tc.table_name=? AND tc.constraint_type='CHECK'
"""
                        : """
SELECT k.conname || ': ' || pg_catalog.pg_get_constraintdef(k.oid)
FROM pg_catalog.pg_constraint k JOIN pg_catalog.pg_class c ON k.conrelid=c.oid
JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=? AND c.relname=? AND k.contype='c'
""";
        String optionQuery =
                t.mysql()
                        ? """
SELECT CONCAT_WS(' · ',engine,table_collation,table_comment) FROM information_schema.tables WHERE table_schema=? AND table_name=?
"""
                        : """
SELECT concat_ws(' · ',pg_catalog.pg_get_userbyid(c.relowner),pg_catalog.obj_description(c.oid),c.reloptions::text)
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON c.relnamespace=n.oid WHERE n.nspname=? AND c.relname=?
""";
        for (String query : List.of(checkQuery, optionQuery)) {
            try (var ps = prepare(db, query, List.of(t.schema(), t.name()));
                    var rs = ps.executeQuery()) {
                while (rs.next()) {
                    String v = Objects.toString(rs.getString(1), "");
                    (query.equals(checkQuery) ? checks : options)
                            .add(ColumnInfo.masked(v) || ColumnInfo.sensitive(v) ? "******" : v);
                }
            }
        }
        if (!t.mysql() && fields.stream().noneMatch(f -> ColumnInfo.sensitive(f.name()))) {
            List<String> lines = new ArrayList<>();
            for (var f : fields)
                lines.add(t.quote(f.name()) + " " + f.type() + (f.nullable() ? "" : " NOT NULL"));
            try (var ps =
                            prepare(
                                    db,
                                    "SELECT pg_catalog.pg_get_constraintdef(k.oid) FROM"
                                        + " pg_catalog.pg_constraint k JOIN pg_catalog.pg_class c"
                                        + " ON k.conrelid=c.oid JOIN pg_catalog.pg_namespace n ON"
                                        + " n.oid=c.relnamespace WHERE n.nspname=? AND c.relname=?"
                                        + " AND k.contype IN ('p','u','c','f')",
                                    List.of(t.schema(), t.name()));
                    var rs = ps.executeQuery()) {
                while (rs.next()) lines.add(rs.getString(1));
            }
            ddl =
                    "-- 结构摘要，仅含字段类型、可空性与约束，不含默认值、生成属性和独立索引\nCREATE TABLE "
                            + t.sqlName()
                            + " (\n  "
                            + String.join(",\n  ", lines)
                            + "\n);";
        }
        if (!t.mysql()) {
            try (var ps =
                            prepare(
                                    db,
                                    "SELECT view_definition FROM information_schema.views WHERE"
                                            + " table_schema=? AND table_name=?",
                                    List.of(t.schema(), t.name()));
                    var rs = ps.executeQuery()) {
                if (rs.next()) {
                    String def = rs.getString(1);
                    ddl = def == null ? "" : "CREATE VIEW " + t.sqlName() + " AS " + def;
                }
            }
        }
        if (ColumnInfo.masked(ddl) || ColumnInfo.sensitive(ddl)) ddl = "";
        return Map.of(
                "indexes",
                indexes,
                "references",
                refs,
                "related",
                related,
                "ddl",
                ddl,
                "fields",
                fields,
                "options",
                options,
                "checks",
                checks);
    }

    static String rule(int r) {
        return switch (r) {
            case DatabaseMetaData.importedKeyCascade -> "CASCADE";
            case DatabaseMetaData.importedKeyRestrict -> "RESTRICT";
            case DatabaseMetaData.importedKeySetNull -> "SET NULL";
            case DatabaseMetaData.importedKeySetDefault -> "SET DEFAULT";
            default -> "NO ACTION";
        };
    }
}
