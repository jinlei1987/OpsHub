package dev.datahub.jdbc;

import java.sql.*;
import java.util.*;

/** 仅返回状态和元数据，不传递复制源地址、用户名、错误正文、默认值或索引表达式。 */
final class Monitoring {
    private Monitoring() {}

    static Map<String,Object> replication(Statement st, boolean mysql) {
        var rows = new ArrayList<List<String>>();
        try {
            if (mysql) {
                try (var rs = replicas(st)) {
                    while (rs.next()) {
                        rows.add(List.of("接收端 " + (rows.size()+1), rs.getString("Replica_IO_Running".replace("Replica", prefix(rs))),
                            rs.getString(prefix(rs)+"_SQL_Running"),
                            Objects.toString(rs.getString("Seconds_Behind_"+(prefix(rs).equals("Replica")?"Source":"Master")), "—"),
                            rs.getString("Last_IO_Errno"), rs.getString("Last_SQL_Errno")));
                    }
                }
                if (rows.isEmpty()) rows.add(List.of("未返回副本通道","—","—","—","—","—"));
            } else {
                try (var rs=st.executeQuery("""
                    SELECT '发送端 '||pid,state,sync_state,extract(epoch FROM replay_lag)::numeric(16,3),
                        pg_wal_lsn_diff(sent_lsn,replay_lsn),NULL::text FROM pg_catalog.pg_stat_replication
                    UNION ALL
                    SELECT '接收端',coalesce((SELECT status FROM pg_catalog.pg_stat_wal_receiver LIMIT 1),'无活跃接收器'),
                        CASE WHEN pg_is_wal_replay_paused() THEN '暂停回放' ELSE '未暂停' END,
                        NULL,pg_wal_lsn_diff(pg_last_wal_receive_lsn(),pg_last_wal_replay_lsn()),NULL
                        WHERE pg_is_in_recovery()
                    """)) {
                    while (rs.next()) {
                        var row = new ArrayList<String>();
                        for (int i=1;i<=6;i++) row.add(Objects.toString(rs.getString(i),"—"));
                        rows.add(row);
                    }
                }
                if (rows.isEmpty()) rows.add(List.of("无可见发送进程","—","—","—","—","—"));
            }
        } catch(SQLException ex) {
            throw new IllegalArgumentException("无法读取复制状态，请检查版本及复制监控权限",ex);
        }
        return Map.of("rows",rows);
    }

    private static String prefix(ResultSet rs) throws SQLException {
        try { rs.findColumn("Replica_IO_Running"); return "Replica"; }
        catch(SQLException legacy) { return "Slave"; }
    }

    private static ResultSet replicas(Statement st) throws SQLException {
        try { return st.executeQuery("SHOW REPLICA STATUS"); }
        catch(SQLException ex) {
            if(ex.getErrorCode()!=1064) throw ex;
            return st.executeQuery("SHOW SLAVE STATUS");
        }
    }

    static final String MYSQL_METRICS = """
        SELECT MAX(IF(variable_name='Questions',variable_value,NULL)),
          SUM(IF(variable_name IN ('Com_commit','Com_rollback'),variable_value,NULL)),
          MAX(IF(variable_name='Threads_connected',variable_value,NULL)),
          MAX(IF(variable_name='Innodb_row_lock_current_waits',variable_value,NULL)),
          MAX(IF(variable_name='Uptime',variable_value,NULL))
        FROM performance_schema.global_status
        """;
    static final String PG_METRICS = """
        SELECT NULL,xact_commit+xact_rollback,numbackends,
          (SELECT count(*) FROM pg_catalog.pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock'),
          extract(epoch FROM now()-greatest(stats_reset,pg_postmaster_start_time()))::bigint
        FROM pg_catalog.pg_stat_database WHERE datname=current_database()
        """;
    static String metrics(Statement st, boolean mysql) throws SQLException {
        if (mysql) return MYSQL_METRICS;
        // 扩展缺失时保留其它指标，不能以事务数冒充语句数。
        try (var rs=st.executeQuery("SELECT to_regclass('public.pg_stat_statements') IS NOT NULL AND coalesce(has_table_privilege(to_regclass('public.pg_stat_statements'),'SELECT'),false)")) {
            if (rs.next() && rs.getBoolean(1))
                return PG_METRICS.replace("SELECT NULL,", "SELECT (SELECT sum(calls) FROM public.pg_stat_statements WHERE dbid=datid),");
        }
        return PG_METRICS;
    }
    static final String MYSQL_HEALTH = """
        SELECT '长事务',CAST(trx_mysql_thread_id AS CHAR),TIMESTAMPDIFF(SECOND,trx_started,NOW()),'秒'
          FROM information_schema.innodb_trx WHERE trx_started<NOW()-INTERVAL 60 SECOND
        UNION ALL SELECT '索引访问',concat(object_name,'.',index_name),count_read,'次'
          FROM performance_schema.table_io_waits_summary_by_index_usage
          WHERE object_schema=database() AND index_name IS NOT NULL AND count_read=0
        UNION ALL SELECT '空闲空间',table_name,data_free,'字节（可能共享）'
          FROM information_schema.tables WHERE table_schema=database() AND data_free>0
        """;
    static final String PG_HEALTH = """
        SELECT '长事务',pid::text,extract(epoch FROM now()-xact_start)::bigint,'秒'
          FROM pg_catalog.pg_stat_activity WHERE datname=current_database() AND xact_start<now()-interval '60 seconds'
        UNION ALL SELECT '索引访问',schemaname||'.'||indexrelname,idx_scan,'次'
          FROM pg_catalog.pg_stat_user_indexes WHERE idx_scan=0
        UNION ALL SELECT '死元组占比',schemaname||'.'||relname,round(100.0*n_dead_tup/nullif(n_live_tup+n_dead_tup,0),1),'%（估计）'
          FROM pg_catalog.pg_stat_user_tables WHERE n_dead_tup>0
        """;
    static final String MYSQL_CATALOG = """
        SELECT '字段',table_name,column_name,concat(column_type,' ',is_nullable,' ',ordinal_position)
        FROM information_schema.columns WHERE table_schema=database()
        UNION ALL SELECT '索引',table_name,index_name,
          group_concat(concat(non_unique,':',coalesce(column_name,'表达式'),':',index_type,':',coalesce(collation,''),':',coalesce(sub_part,0)) ORDER BY seq_in_index)
        FROM information_schema.statistics WHERE table_schema=database() GROUP BY table_name,index_name ORDER BY 1,2,3
        """;
    static final String PG_CATALOG = """
        SELECT '字段',n.nspname||'.'||c.relname,a.attname,concat(pg_catalog.format_type(a.atttypid,a.atttypmod),' ',a.attnotnull,' ',a.attnum)
        FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid=a.attrelid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
        WHERE a.attnum>0 AND NOT a.attisdropped AND c.relkind IN ('r','p') AND n.nspname !~ '^pg_' AND n.nspname<>'information_schema'
        UNION ALL SELECT '索引',schemaname||'.'||tablename,indexname,md5(indexdef) FROM pg_catalog.pg_indexes
        WHERE schemaname !~ '^pg_' AND schemaname<>'information_schema' ORDER BY 1,2,3
        """;
}
