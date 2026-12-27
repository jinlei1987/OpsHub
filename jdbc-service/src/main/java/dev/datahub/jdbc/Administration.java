package dev.datahub.jdbc;

import com.fasterxml.jackson.databind.JsonNode;
import java.sql.*;
import java.util.*;

final class Administration {
    private static String id(String name, boolean mysql) {
        if (!name.matches("[\\p{L}0-9_.$-]{1,63}") || name.getBytes(java.nio.charset.StandardCharsets.UTF_8).length>63)
            throw new IllegalArgumentException("名称过长或含特殊符号");
        String q=mysql?"`":"\"";
        return q+name+q;
    }
    static Map<String,Object> run(Connection c,Target t,String action,JsonNode options) throws SQLException {
        boolean mysql=t.kind().equals("mysql");
        String schema=mysql?t.database():(t.schema().isEmpty()?c.getSchema():t.schema());
        String name=options.path("name").asText(),op=options.path("op").asText();
        if (!Set.of("mysql","postgres").contains(t.kind()))
            throw new IllegalArgumentException("此驱动不支持管理操作");
        String subject=id(name,mysql);
        if(action.equals("admin_info"))return view(c,schema,name);
        String sql;
        if(action.equals("view_save")){
            String body=Queries.checkedSelect(options.path("body").asText());
            if(body.contains(";")||!body.matches("(?is)^(select|with)\\s+.*"))throw new IllegalArgumentException("仅支持只读视图");
            boolean update=op.equals("replace");
            if(!update&&!op.equals("create"))throw new IllegalArgumentException("视图操作无效");
            if(update && !Objects.equals(view(c,schema,name).get("body"), options.path("base").asText()))
                throw new IllegalArgumentException("视图已经变化，请重新读取");
            // MySQL ALTER VIEW 默认重置定义者和安全属性，无法无损保留时要求改用原生工具。
            if (update && mysql) {
                try(var check=c.prepareStatement("SELECT 1 FROM information_schema.views WHERE table_schema=? AND table_name=? AND definer=CURRENT_USER() AND security_type='DEFINER' AND check_option='NONE'")){
                    check.setString(1,schema);
                    check.setString(2,name);
                    try(var current=check.executeQuery()){
                        if(!current.next())throw new IllegalArgumentException("无法保留此视图的定义者或安全属性，未执行修改");
                    }
                }
            }
            sql=(update?(mysql?"ALTER":"CREATE OR REPLACE"):"CREATE")+" VIEW "+id(schema,mysql)+"."+subject+" AS "+body;
        } else if(action.equals("account_change")) {
            sql=account(t,options,mysql,op,subject);
        } else throw new IllegalArgumentException("无效操作");
        try(Statement s=c.createStatement()){
            s.setQueryTimeout(15);
            s.executeUpdate(sql);
        }
        return Map.of("ok",true);
    }
    private static String account(Target t,JsonNode o,boolean mysql,String op,String user) {
        String host=o.path("host").asText();
        if(mysql && o.path("name").asText().length()>32)
            throw new IllegalArgumentException("账号长度超出限制");
        if(mysql){
            if(!host.matches("[a-zA-Z0-9._%:-]{1,128}"))throw new IllegalArgumentException("请填写账号来源");
            user+="@'"+host+"'";
        }
        String target=mysql?id(t.database(),true)+".*":"DATABASE "+id(t.database(),false);
        String grant=mysql?"SELECT":"CONNECT";
        return switch(op){
            case "create","password" -> {
                String password=o.path("secret").asText();
                if(!password.matches("[^\\p{Cntrl}\\\\']{8,128}"))throw new IllegalArgumentException("请输入 8 至 128 位密码，不含反斜线、单引号与控制符");
                yield (op.equals("create")?"CREATE":"ALTER")+" USER "+user+(mysql?" IDENTIFIED BY ":" PASSWORD ")+"'"+password+"'";
            }
            case "role" -> "CREATE ROLE "+user;
            case "grant" -> "GRANT "+grant+" ON "+target+" TO "+user;
            case "revoke" -> "REVOKE "+grant+" ON "+target+" FROM "+user;
            case "join","leave" -> {
                String role=id(o.path("role").asText(),mysql)+(mysql?"@'%'":"");
                yield op.equals("join")?"GRANT "+role+" TO "+user:"REVOKE "+role+" FROM "+user;
            }
            default -> throw new IllegalArgumentException("未知账号操作");
        };
    }
    private static Map<String,Object> view(Connection c,String schema,String name) throws SQLException {
        String body;
        try(var stmt=c.prepareStatement("SELECT view_definition FROM information_schema.views WHERE table_schema=? AND table_name=?")){
            stmt.setQueryTimeout(10);stmt.setString(1,schema);
            stmt.setString(2,name);
            try(var rs=stmt.executeQuery()){
                if(!rs.next()||(body=rs.getString(1))==null)throw new IllegalArgumentException("视图不存在或无权读取定义");
            }
        }
        var deps=new ArrayList<String>();
        try(var stmt=c.prepareStatement("SELECT table_schema,table_name,view_schema,view_name FROM information_schema.view_table_usage WHERE (view_schema=? AND view_name=?) OR (table_schema=? AND table_name=?)")){
            stmt.setQueryTimeout(10);stmt.setString(1,schema);stmt.setString(2,name);stmt.setString(3,schema);stmt.setString(4,name);
            stmt.setMaxRows(200);
            try(var rs=stmt.executeQuery()){
                while(rs.next())deps.add(rs.getString(3)+"."+rs.getString(4)+" → "+rs.getString(1)+"."+rs.getString(2));
            }
        }
        return Map.of("body",body,"deps",deps);
    }
}
