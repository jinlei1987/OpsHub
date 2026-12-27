package dev.datahub.jdbc;

import static dev.datahub.jdbc.ColumnRules.require;
import com.fasterxml.jackson.databind.JsonNode;
import java.sql.*;
import java.util.*;

final class Programs {
    static Map<String,Object> read(Connection db, Target target, JsonNode req) throws SQLException {
        db.setReadOnly(true);
        String kind=req.path("kind").asText(), id=req.path("id").asText();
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
                String ddl=rs.getString(mysql?3:1);
                require(ddl!=null && ddl.length()<=500000,"没有查看权限或定义过长");
                require(!ddl.matches("(?is).*(password|passwd|token|secret|private.key|api.key|credential|密码|密钥).*"),"定义可能包含凭据，已停止展示");
                return Map.of("ddl",ddl);
            }
        }
    }
    private static String quote(String name){ return "`"+name.replace("`","``")+"`"; }
}
