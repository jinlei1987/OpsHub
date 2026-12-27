package dev.datahub.jdbc;

import java.sql.*;
import java.util.*;

final class Directory {
    private static final String MYSQL = """
        SELECT c.TABLE_SCHEMA,c.TABLE_NAME,t.TABLE_TYPE,t.TABLE_COMMENT,c.COLUMN_NAME,
               c.COLUMN_TYPE,c.IS_NULLABLE,c.COLUMN_COMMENT
        FROM information_schema.COLUMNS c JOIN information_schema.TABLES t
        ON t.TABLE_SCHEMA=c.TABLE_SCHEMA AND t.TABLE_NAME=c.TABLE_NAME
        WHERE c.TABLE_SCHEMA=database()
          AND locate(lower(?),lower(concat_ws(' ',c.TABLE_NAME,t.TABLE_COMMENT,c.COLUMN_NAME,c.COLUMN_COMMENT)))>0
        ORDER BY c.TABLE_NAME,c.ORDINAL_POSITION
        """;
    private static final String PG = """
        SELECT n.nspname,t.relname,CASE WHEN t.relkind IN ('v','m') THEN 'VIEW' ELSE 'BASE TABLE' END,
            obj_description(t.oid,'pg_class'),a.attname,format_type(a.atttypid,a.atttypmod),
            CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END,col_description(t.oid,a.attnum)
        FROM pg_catalog.pg_class t JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace
        JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum>0 AND NOT a.attisdropped
        WHERE t.relkind IN ('r','v','m','p','f') AND n.nspname !~ '^pg_' AND n.nspname<>'information_schema'
          AND has_schema_privilege(n.oid,'USAGE') AND has_column_privilege(t.oid,a.attnum,'SELECT,INSERT,UPDATE,REFERENCES')
          AND strpos(lower(concat_ws(' ',t.relname,obj_description(t.oid,'pg_class'),a.attname,
                 col_description(t.oid,a.attnum))),lower(?))>0
        ORDER BY n.nspname,t.relname,a.attnum
        """;
    static Map<String,Object> read(Connection db,Target target,String text) throws SQLException {
        boolean mysql = target.kind().equals("mysql");
        if ((!mysql && !target.kind().equals("postgres")) || text.length()>128)
            throw new IllegalArgumentException("对象搜索参数无效");
        db.setReadOnly(true);
        return rows(db,mysql ? MYSQL : PG,text);
    }
    static Map<String,Object> inspect(Connection db, Target t, boolean capacity) throws SQLException {
        db.setReadOnly(true);
        if (t.kind().equals("mysql")) {
            return rows(db, capacity ? """
                SELECT TABLE_NAME,COALESCE(DATA_LENGTH,0),COALESCE(INDEX_LENGTH,0)
                FROM information_schema.tables WHERE table_schema=database() AND TABLE_TYPE='BASE TABLE'
                ORDER BY DATA_LENGTH+INDEX_LENGTH DESC
                """ : """
                SELECT c.table_name,c.column_name,c.column_type,c.is_nullable,c.column_default IS NOT NULL,
                       c.extra,c.column_key,c.column_comment,c.collation_name
                FROM information_schema.columns c JOIN information_schema.tables t
                ON c.table_schema=t.table_schema AND c.table_name=t.table_name
                WHERE c.table_schema=database() AND t.table_type='BASE TABLE'
                ORDER BY c.table_name,c.ordinal_position
                """);
        }
        if (!t.kind().equals("postgres")) throw new IllegalArgumentException("驱动不支持目录检查");
        String schema=t.schema().isEmpty()?db.getSchema():t.schema();
        return rows(db,capacity ? """
            SELECT t.relname,pg_table_size(t.oid),pg_indexes_size(t.oid)
            FROM pg_class t JOIN pg_namespace n ON n.oid=t.relnamespace
            WHERE n.nspname=? AND t.relkind='r' AND has_table_privilege(t.oid,'SELECT')
            ORDER BY pg_total_relation_size(t.oid) DESC
            """ : """
            SELECT t.relname,a.attname,format_type(a.atttypid,a.atttypmod),
              CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END, a.atthasdef::int,
              a.attidentity::text||a.attgenerated::text,
              CASE WHEN EXISTS(SELECT 1 FROM pg_index i WHERE i.indrelid=t.oid AND a.attnum=ANY(i.indkey)) THEN 'INDEX' ELSE '' END,
              col_description(t.oid,a.attnum),CASE WHEN a.attcollation>0 AND a.attcollation<>(SELECT typcollation FROM pg_type WHERE oid=a.atttypid) THEN 'custom' ELSE '' END
            FROM pg_class t JOIN pg_namespace n ON n.oid=t.relnamespace JOIN pg_attribute a ON a.attrelid=t.oid
            WHERE n.nspname=? AND t.relkind IN ('r','p') AND a.attnum>0 AND NOT a.attisdropped
              AND has_table_privilege(t.oid,'SELECT')
            ORDER BY t.relname,a.attnum
            """,schema);
    }
    static Map<String,Object> relations(Connection db,Target target) throws SQLException {
        db.setReadOnly(true);
        return switch(target.kind()) {
            case "mysql" -> rows(db,"""
                SELECT TABLE_SCHEMA,TABLE_NAME,COLUMN_NAME,REFERENCED_TABLE_SCHEMA,REFERENCED_TABLE_NAME,
                       REFERENCED_COLUMN_NAME,CONSTRAINT_NAME FROM information_schema.KEY_COLUMN_USAGE
                WHERE TABLE_SCHEMA=database() AND REFERENCED_TABLE_NAME IS NOT NULL
                ORDER BY TABLE_NAME,CONSTRAINT_NAME,ORDINAL_POSITION
                """);
            case "postgres" -> rows(db,"""
                SELECT n.nspname,t.relname,a.attname,m.nspname,u.relname,b.attname,k.conname
                FROM pg_catalog.pg_constraint k JOIN pg_catalog.pg_class t ON k.conrelid=t.oid
                JOIN pg_catalog.pg_class u ON k.confrelid=u.oid
                JOIN pg_catalog.pg_namespace n ON t.relnamespace=n.oid
                JOIN pg_catalog.pg_namespace m ON u.relnamespace=m.oid
                CROSS JOIN LATERAL generate_subscripts(k.conkey,1) i
                JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.conkey[i]
                JOIN pg_catalog.pg_attribute b ON b.attrelid=u.oid AND b.attnum=k.confkey[i]
                WHERE k.contype='f' AND has_schema_privilege(n.oid,'USAGE') AND has_schema_privilege(m.oid,'USAGE')
                AND has_column_privilege(t.oid,a.attnum,'SELECT') AND has_column_privilege(u.oid,b.attnum,'SELECT')
                ORDER BY n.nspname,t.relname,k.conname,i
                """);
            default -> throw new IllegalArgumentException("该驱动不支持外键图");
        };
    }
    static Map<String,Object> rows(Connection db,String sql,String... args) throws SQLException {
        try (var s=db.prepareStatement(sql)) {
            s.setQueryTimeout(10);
            s.setMaxRows(10001);
            for (int i=0;i<args.length;i++) s.setString(i+1,args[i]);
            try (var rs=s.executeQuery()) {
                List<String[]> rows=new ArrayList<>();
                int count=rs.getMetaData().getColumnCount(), size=0;
                while(rs.next()) {
                    var row=new String[count];
                    for(int i=0;i<count;i++) {
                        row[i]=Objects.toString(rs.getString(i+1),"");
                        size+=row[i].length();
                    }
                    if(rows.size()==10000 || size>1500000) return Map.of("rows",rows,"more",true);
                    rows.add(row);
                }
                return Map.of("rows",rows,"more",false);
            }
        }
    }
}
