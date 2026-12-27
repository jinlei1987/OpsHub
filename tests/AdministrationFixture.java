package dev.datahub.jdbc;

import java.lang.reflect.Proxy;
import java.sql.Connection;
import java.sql.Statement;
import java.util.ArrayList;
import com.fasterxml.jackson.databind.ObjectMapper;

/** No network, credentials, or JDBC driver. Only capture the generated operation. */
public final class AdministrationFixture {
    public static void main(String[] args) throws Exception {
        var operations = new ArrayList<String>();
        var statement = (Statement) Proxy.newProxyInstance(Statement.class.getClassLoader(),
            new Class[]{Statement.class}, (obj, method, values) -> {
                if (method.getName().equals("executeUpdate")) operations.add((String)values[0]);
                return 0;
            });
        var connection = (Connection) Proxy.newProxyInstance(Connection.class.getClassLoader(),
            new Class[]{Connection.class}, (obj, method, values) -> {
                if (method.getName().equals("createStatement")) return statement;
                throw new AssertionError("意外访问");
            });
        for (var kind : new String[]{"mysql","postgres"}) {
            var fixture = new Target(kind,"fixture.invalid",1,"sample","","",false,"public");
            var options = new ObjectMapper().createObjectNode().put("op","create")
                .put("name","order_view").put("host","localhost").put("body","SELECT id FROM orders");
            Administration.run(connection,fixture,"view_save",options);
            if (!operations.remove(0).startsWith("CREATE VIEW ")) throw new AssertionError();
            for (var bad : new String[]{"SELECT 1; DROP TABLE orders","DELETE FROM orders"}) {
                try {
                    Administration.run(connection,fixture,"view_save",options.put("body",bad));
                    throw new AssertionError();
                } catch (IllegalArgumentException expected) {}
            }
            for(var action : new String[]{"grant","revoke","join","leave","role","create","password"}) {
                options.put("op",action).put("role","readers").put("secret",java.util.UUID.randomUUID().toString());
                Administration.run(connection,fixture,"account_change",options);
                if (operations.remove(0).contains(";")) throw new AssertionError();
            }
            try {
                Administration.run(connection,fixture,"account_change",options.put("name","bad;input"));
                throw new AssertionError();
            } catch (IllegalArgumentException expected) {}
            if (!operations.isEmpty()) throw new AssertionError();
        }
    }
}
