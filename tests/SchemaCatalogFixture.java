package dev.datahub.jdbc;

import java.lang.reflect.Proxy;
import java.sql.*;
import java.util.*;
import java.util.logging.Logger;

public final class SchemaCatalogFixture {
    private static ResultSet namespaces(List<String> values) {
        var index = new int[] {-1};
        return (ResultSet)
                Proxy.newProxyInstance(
                        ResultSet.class.getClassLoader(),
                        new Class[] {ResultSet.class},
                        (obj, method, args) -> {
                            return switch (method.getName()) {
                                case "next" -> ++index[0] < values.size();
                                case "getString" -> values.get(index[0]);
                                case "close" -> null;
                                default -> throw new AssertionError("意外目录调用 " + method);
                            };
                        });
    }

    private static ResultSet tables() {
        var rows =
                List.of(
                        Map.of(
                                "TABLE_NAME", "items",
                                "TABLE_SCHEM", "REPORT",
                                "TABLE_TYPE", "TABLE",
                                "TABLE_CAT", "AWS7"),
                        Map.of(
                                "TABLE_NAME", "audit",
                                "TABLE_SCHEM", "REPORT",
                                "TABLE_TYPE", "VIEW",
                                "TABLE_CAT", "AWS7"),
                        Map.of(
                                "TABLE_NAME", "ignored",
                                "TABLE_SCHEM", "PUBLIC",
                                "TABLE_TYPE", "TABLE",
                                "TABLE_CAT", "AWS7"));
        var index = new int[] {-1};
        return (ResultSet)
                Proxy.newProxyInstance(
                        ResultSet.class.getClassLoader(),
                        new Class[] {ResultSet.class},
                        (obj, method, args) -> {
                            return switch (method.getName()) {
                                case "next" -> ++index[0] < rows.size();
                                case "getString" -> rows.get(index[0]).get((String) args[0]);
                                case "close" -> null;
                                default -> throw new AssertionError("意外表目录调用 " + method);
                            };
                        });
    }

    private static void checkLegacyCatalog(DatabaseMetaData metadata) throws SQLException {
        var root = new Target("kingbase", "localhost", 54321, "AWS7", "", "", false, "");
        var scoped = new Target("kingbase", "localhost", 54321, "AWS7", "", "", false, "REPORT");
        for (var mode : List.of("unsupported", "old-api", "state", "null", "blank")) {
            var legacy =
                    (Connection)
                            Proxy.newProxyInstance(
                                    Connection.class.getClassLoader(),
                                    new Class[] {Connection.class},
                                    (obj, method, args) -> switch (method.getName()) {
                                        case "getSchema" -> switch (mode) {
                                            case "unsupported" -> throw new SQLFeatureNotSupportedException();
                                            case "state" -> throw new SQLException("unsupported", "0A000");
                                            case "old-api" -> throw new AbstractMethodError();
                                            case "blank" -> " ";
                                            default -> null;
                                        };
                                        case "getCatalog" -> "AWS7";
                                        case "getMetaData" -> metadata;
                                        case "createStatement" -> throw new SQLException("无目录权限");
                                        default -> throw new AssertionError("意外驱动调用 " + method);
                                    });
            var catalog = Queries.catalog(legacy, root);
            if (!List.of("REPORT.items", "REPORT.audit", "PUBLIC.ignored").equals(catalog.get("objects"))
                    || !List.of("REPORT.audit").equals(catalog.get("views"))
                    || catalog.containsKey("schemas"))
                throw new AssertionError("旧驱动应保留带模式前缀的平铺目录 " + mode);
            try {
                Queries.catalog(legacy, scoped);
                throw new AssertionError("指定模式不可退回全量目录");
            } catch (IllegalArgumentException expected) {
                if (!expected.getMessage().contains("模式")) throw expected;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        var schemaStatements = new ArrayList<String>();
        var statement =
                (Statement)
                        Proxy.newProxyInstance(
                                Statement.class.getClassLoader(),
                                new Class[] {Statement.class},
                                (obj, method, values) -> {
                                    return switch (method.getName()) {
                                        case "executeQuery" -> namespaces(List.of("PUBLIC", "REPORT"));
                                        case "setQueryTimeout", "close" -> null;
                                        default -> throw new AssertionError("意外语句调用 " + method);
                                    };
                                });
        var prepared =
                (PreparedStatement)
                        Proxy.newProxyInstance(
                                PreparedStatement.class.getClassLoader(),
                                new Class[] {PreparedStatement.class},
                                (obj, method, values) -> {
                                    return switch (method.getName()) {
                                        case "setString" -> {
                                            schemaStatements.add("schema=" + values[1]);
                                            yield null;
                                        }
                                        case "executeQuery" -> namespaces(List.of("REPORT"));
                                        case "close" -> null;
                                        default -> throw new AssertionError("意外模式语句调用 " + method);
                                    };
                                });
        var metadata =
                (DatabaseMetaData)
                        Proxy.newProxyInstance(
                                DatabaseMetaData.class.getClassLoader(),
                                new Class[] {DatabaseMetaData.class},
                                (obj, method, values) -> {
                                    return switch (method.getName()) {
                                        case "getTables" -> tables();
                                        case "getDatabaseProductVersion" -> "V8R6";
                                        default -> throw new AssertionError("意外元数据调用 " + method);
                                    };
                                });
        var connection =
                (Connection)
                        Proxy.newProxyInstance(
                                Connection.class.getClassLoader(),
                                new Class[] {Connection.class},
                                (obj, method, values) -> {
                                    return switch (method.getName()) {
                                        case "getSchema" -> "REPORT";
                                        case "getCatalog" -> "AWS7";
                                        case "getMetaData" -> metadata;
                                        case "createStatement" -> statement;
                                        case "prepareStatement" -> {
                                            schemaStatements.add((String) values[0]);
                                            yield prepared;
                                        }
                                        case "close" -> null;
                                        default -> throw new AssertionError("意外连接调用 " + method);
                                    };
                                });
        var target = new Target("kingbase", "localhost", 54321, "AWS7", "", "", false, "REPORT");
        var catalog = Queries.catalog(connection, target);
        if (!"REPORT".equals(catalog.get("schema"))) throw new AssertionError("缺少当前模式");
        if (!new HashSet<>((Collection<?>) catalog.get("schemas")).equals(Set.of("PUBLIC", "REPORT")))
            throw new AssertionError("缺少可见模式");
        if (!catalog.get("objects").equals(List.of("REPORT.items", "REPORT.audit")))
            throw new AssertionError("表未按模式过滤");
        if (!catalog.get("views").equals(List.of("REPORT.audit")))
            throw new AssertionError("视图未按模式过滤");
        checkLegacyCatalog(metadata);

        var driver =
                new Driver() {
                    @Override
                    public Connection connect(String url, Properties info) {
                        return acceptsURL(url) ? connection : null;
                    }

                    @Override
                    public boolean acceptsURL(String url) {
                        return url.startsWith("jdbc:kingbase8://");
                    }

                    @Override
                    public DriverPropertyInfo[] getPropertyInfo(String url, Properties info) {
                        return new DriverPropertyInfo[0];
                    }

                    @Override
                    public int getMajorVersion() {
                        return 1;
                    }

                    @Override
                    public int getMinorVersion() {
                        return 0;
                    }

                    @Override
                    public boolean jdbcCompliant() {
                        return false;
                    }

                    @Override
                    public Logger getParentLogger() {
                        return Logger.getGlobal();
                    }
                };
        DriverManager.registerDriver(driver);
        try (var ignored = target.connect("")) {
            if (!schemaStatements.contains("schema=REPORT")
                    || schemaStatements.stream().noneMatch(sql -> sql.contains("pg_catalog.set_config")))
                throw new AssertionError("连接后未切换 search_path");
        } finally {
            DriverManager.deregisterDriver(driver);
        }
    }
}
