package dev.datahub.jdbc;

import static dev.datahub.jdbc.ColumnRules.require;
import com.fasterxml.jackson.databind.JsonNode;
import java.sql.*;
import java.util.*;

final class Programs {
    private static final List<String> ORACLE_KINDS = List.of(
            "PROCEDURE", "FUNCTION", "PACKAGE", "PACKAGE BODY", "TRIGGER", "SEQUENCE",
            "INDEX", "SYNONYM", "MATERIALIZED VIEW", "TYPE", "TYPE BODY");
    private static final String ORACLE_SCOPE =
            " FROM SYS.ALL_OBJECTS WHERE OWNER = SYS_CONTEXT('USERENV','CURRENT_SCHEMA')"
                    + " AND SUBOBJECT_NAME IS NULL AND GENERATED = 'N' AND OBJECT_NAME NOT LIKE 'BIN$%'";

    static Map<String, List<String>> oracleCatalog(Connection db) throws SQLException {
        var groups = new LinkedHashMap<String, List<String>>();
        for (String kind : ORACLE_KINDS) groups.put(kind, new ArrayList<>());
        String sql = "SELECT OBJECT_TYPE, OBJECT_NAME FROM (SELECT OBJECT_TYPE, OBJECT_NAME,"
                + " ROW_NUMBER() OVER (PARTITION BY OBJECT_TYPE ORDER BY OBJECT_NAME) rn"
                + ORACLE_SCOPE + " AND OBJECT_TYPE IN ('" + String.join("','", ORACLE_KINDS)
                + "')) WHERE rn <= 5001 ORDER BY OBJECT_TYPE, rn";
        try (var stmt = db.createStatement()) {
            stmt.setQueryTimeout(6);
            stmt.setFetchSize(200);
            try (var rs = stmt.executeQuery(sql)) {
                while (rs.next()) groups.get(rs.getString(1)).add(rs.getString(2));
            }
        }
        return groups;
    }

    private static Map<String, Object> oracleDefinition(Connection db, String kind, String id)
            throws SQLException {
        require(ORACLE_KINDS.contains(kind) && !id.isEmpty() && id.length() <= 128, "无效 Oracle 对象");
        String type = switch (kind) {
            case "PACKAGE", "TYPE" -> kind + "_SPEC";
            default -> kind.replace(' ', '_');
        };
        try (var ps = db.prepareStatement("SELECT SYS.DBMS_METADATA.GET_DDL(?, OBJECT_NAME, OWNER)"
                + ORACLE_SCOPE + " AND OBJECT_TYPE = ? AND OBJECT_NAME = ?")) {
            ps.setQueryTimeout(8);
            ps.setString(1, type);
            ps.setString(2, kind);
            ps.setString(3, id);
            try (var rs = ps.executeQuery()) {
                require(rs.next(), "对象已变化或不可见");
                var ddl = rs.getClob(1);
                require(ddl != null && ddl.length() <= 500000, "没有查看权限或定义过长");
                return definition(ddl.getSubString(1, (int) ddl.length()));
            }
        } catch (SQLException ex) {
            if (Set.of(1031, 31603, 31604, 942).contains(ex.getErrorCode()))
                throw new IllegalArgumentException("对象已变化，或当前账户无权查看 Oracle 定义");
            throw ex;
        }
    }

    static Map<String,Object> read(Connection db, Target target, JsonNode req) throws SQLException {
        String kind=req.path("kind").asText(), id=req.path("id").asText();
        if (target.kind().equals("oracle")) return oracleDefinition(db, kind, id);
        db.setReadOnly(true);
        require(Set.of("PROCEDURE","FUNCTION","TRIGGER").contains(kind),"无效对象类型");
        boolean mysql=target.kind().equals("mysql"), trigger=kind.equals("TRIGGER");
        String schema=mysql?target.database():target.schema().isEmpty()?"public":target.schema();
        String sql;
        if (mysql) {
            sql=trigger?"SELECT TRIGGER_NAME,CONCAT(TRIGGER_NAME,' · ',EVENT_OBJECT_TABLE) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=?"
                :"SELECT ROUTINE_NAME,ROUTINE_NAME FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA=? AND ROUTINE_TYPE='"+kind+"'";
        } else if (trigger) {
            sql="SELECT t.oid,t.tgname||' · '||c.relname FROM pg_catalog.pg_trigger t JOIN pg_catalog.pg_class c ON c.oid=t.tgrelid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=? AND NOT t.tgisinternal AND has_schema_privilege(n.oid,'USAGE') AND has_table_privilege(c.oid,'SELECT,TRIGGER')";
        } else {
            sql="SELECT p.oid,p.proname||'('||pg_catalog.pg_get_function_identity_arguments(p.oid)||')' FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=? AND has_schema_privilege(n.oid,'USAGE') AND has_function_privilege(p.oid,'EXECUTE') AND p.prokind="+(kind.equals("PROCEDURE")?"'p'":"'f'");
        }
        var rows=new ArrayList<List<String>>();
        try(var ps=db.prepareStatement(sql+" ORDER BY 2 LIMIT 5001")){
            ps.setQueryTimeout(8);
            ps.setString(1,schema);
            try(var rs=ps.executeQuery()){
                while(rs.next()&&rows.size()<5001) rows.add(List.of(rs.getString(1),rs.getString(2)));
            }
        }
        if(id.isEmpty())return Map.of("rows",rows.subList(0,Math.min(5000,rows.size())),"more",rows.size()>5000);
        require(rows.stream().anyMatch(r->r.get(0).equals(id)),"对象已变化或不可见");
        String query=mysql?"SHOW CREATE "+kind+" "+quote(schema)+"."+quote(id)
            :"SELECT pg_catalog."+(trigger?"pg_get_triggerdef":"pg_get_functiondef")+"("+Long.parseLong(id)+"::oid)";
        try(var stmt=db.createStatement()){
            stmt.setQueryTimeout(8);
            try(var rs=stmt.executeQuery(query)){
                require(rs.next(),"无法读取定义");
                return definition(rs.getString(mysql?3:1));
            }
        }
    }
    private static Map<String, Object> definition(String ddl) {
        require(ddl != null && !ddl.isBlank() && ddl.length() <= 500000, "没有查看权限或定义过长");
        require(!ddl.matches("(?is).*(password|passwd|token|secret|private.key|api.key|credential|密码|密钥).*"),
                "定义可能包含凭据，已停止展示");
        return Map.of("ddl", ddl);
    }
    private static String quote(String name){ return "`"+name.replace("`","``")+"`"; }
}
