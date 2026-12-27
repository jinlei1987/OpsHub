package dev.datahub.jdbc;

import com.fasterxml.jackson.databind.JsonNode;
import java.sql.*;
import java.util.*;

final class Grants {
    private static final String INVALID="请核对账号、表和直接权限后重新预览";
    private static final String MYSQL_ACCOUNTS="""
        SELECT User,Host,IF(account_locked='Y','已锁定 / 角色','可登录'),
          COALESCE((SELECT GROUP_CONCAT(CONCAT(e.FROM_USER,'@',e.FROM_HOST))
          FROM mysql.role_edges e WHERE e.TO_USER=u.User AND e.TO_HOST=u.Host),'')
        FROM mysql.user u WHERE User<>'' ORDER BY User,Host
        """;
    private static final String PG_ACCOUNTS="""
        SELECT rolname,'',CASE WHEN rolcanlogin THEN '可登录' ELSE '角色' END,
          (SELECT string_agg(r.rolname,', ') FROM pg_catalog.pg_auth_members a
            JOIN pg_catalog.pg_roles r ON r.oid=a.roleid WHERE a.member=u.oid)
        FROM pg_catalog.pg_roles u ORDER BY rolname
        """;
    private static final String MYSQL_DIRECT="""
        SELECT u.User,u.Host,p.PRIVILEGE_TYPE,p.IS_GRANTABLE
          FROM information_schema.TABLE_PRIVILEGES p
          JOIN mysql.user u ON p.GRANTEE=concat(quote(u.User),'@',quote(u.Host))
          WHERE p.TABLE_SCHEMA=database() AND p.TABLE_NAME=?
        """;
    private static final String PG_DIRECT="""
        SELECT r.rolname,'',a.privilege_type,CASE WHEN a.is_grantable THEN 'YES' ELSE 'NO' END
          FROM pg_catalog.pg_class t JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace
          CROSS JOIN LATERAL pg_catalog.aclexplode(t.relacl) a
          JOIN pg_catalog.pg_roles r ON a.grantee=r.oid
          WHERE n.nspname=? AND t.relname=? AND a.grantee<>t.relowner
        """;
    private static String identifier(JsonNode req,String field) {
        String name=req.path(field).asText();
        if(!name.matches("[\\p{L}\\p{N}_.-]{1,128}")) throw new IllegalArgumentException(INVALID);
        return name;
    }
    private static boolean mysql(Target t) {
        if(!Set.of("postgres","mysql").contains(t.kind())) throw new IllegalArgumentException(INVALID);
        return t.kind().equals("mysql");
    }
    private static List<String[]> rows(Connection db,String sql,String... args) throws SQLException {
        var result=Directory.rows(db,sql,args);
        if(Boolean.TRUE.equals(result.get("more"))) throw new IllegalArgumentException("授权条目过多，请使用管理客户端");
        @SuppressWarnings("unchecked") var rows=(List<String[]>)result.get("rows");
        return rows;
    }
    static Map<String,Object> list(Connection db,Target t,JsonNode req) throws SQLException {
        boolean my=mysql(t);
        String schema=identifier(req,"schema"), table=identifier(req,"table");
        if((my&&!schema.equals(t.database())) || (!my&&(schema.startsWith("pg_")||schema.equals("information_schema"))))
            throw new IllegalArgumentException(INVALID);
        var objects=my ? rows(db,"SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA=database() AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'",table)
            :rows(db,"SELECT table_name FROM information_schema.tables WHERE table_schema=? AND table_name=? AND table_type='BASE TABLE'",schema,table);
        if(objects.size()!=1 || !objects.get(0)[0].equals(table)) throw new IllegalArgumentException(INVALID);
        return Map.of("accounts",rows(db,my?MYSQL_ACCOUNTS:PG_ACCOUNTS),
                "direct",my?rows(db,MYSQL_DIRECT,table):rows(db,PG_DIRECT,schema,table));
    }
    static Map<String,Object> change(Connection db,Target t,JsonNode req) throws SQLException {
        boolean my=mysql(t);
        String schema=identifier(req,"schema"),table=identifier(req,"table");
        String user=identifier(req,"account"),host=req.path("host").asText(),perm=req.path("permission").asText();
        if(!req.path("grant").isBoolean()||!Set.of("SELECT","INSERT","UPDATE","DELETE").contains(perm)
                ||(my?!host.matches("[a-zA-Z0-9._%:-]{1,255}"):!host.isEmpty()))
            throw new IllegalArgumentException(INVALID);
        boolean grant=req.get("grant").asBoolean();
        var snapshot=list(db,t,req);
        if(((List<?>)snapshot.get("accounts")).stream().map(String[].class::cast)
                .noneMatch(r->r[0].equals(user)&&r[1].equals(host))) throw new IllegalArgumentException(INVALID);
        var current=((List<?>)snapshot.get("direct")).stream().map(String[].class::cast)
                .filter(r->r[0].equals(user)&&r[1].equals(host)&&r[2].equals(perm)).toList();
        if(grant?!current.isEmpty():current.size()!=1||!"NO".equals(current.get(0)[3]))
            throw new IllegalArgumentException(INVALID);
        String q=my?"\u0060":"\"";
        String principal=my?"'"+user+"'@'"+host+"'":q+user+q;
        String sql=(grant?"GRANT ":"REVOKE ")+perm+" ON "+q+schema+q+"."+q+table+q+
                (grant?" TO ":" FROM ")+principal;
        try(var stmt=db.createStatement()){
            stmt.setQueryTimeout(10);
            stmt.execute(sql);
        }
        return Map.of("sent",true);
    }
}
