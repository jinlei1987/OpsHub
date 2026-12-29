import { delimiter, join } from "node:path";
const java =
  process.platform === "win32" ? "runtime/bin/java.exe" : "runtime/bin/java";
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
const cwd = process.env.DATAHUB_TEST_RESOURCES || "src-tauri/resources";
for (const kind of [
  "mysql",
  "postgres",
  "oracle",
  "dm",
  "kingbase",
  "gbase8a",
  "gbase8s",
  "gbase8c",
]) {
  const optional =
    kind !== "postgres" &&
    (kind !== "mysql" || process.env.DATAHUB_PUBLIC_BUILD === "1");
  test(
    "JDBC URL " + kind,
    { skip: optional && !existsSync(cwd + "/drivers/" + kind) },
    () => {
      const dir = "drivers/" + kind;
      const jars = readdirSync(cwd + "/" + dir).filter((file) =>
        file.endsWith(".jar"),
      );
      assert.equal(jars.length, 1);
      const inspected = spawnSync(
        java,
        ["-cp", "lib/*", "dev.datahub.jdbc.Bridge"],
        {
          cwd,
          input: JSON.stringify({
            action: "inspect",
            file: dir + "/" + jars[0],
          }),
          encoding: "utf8",
          timeout: 10000,
        },
      );
      const info = JSON.parse(inspected.stdout);
      assert.ok(
        info.driverClass && info.name && info.version,
        inspected.stdout,
      );
      function probe(server, database) {
        const profile = { kind, host: "127.0.0.1", port: 1234, server, database };
        const { stdout, status, error } = spawnSync(
          java,
          ["-cp", "lib/*" + delimiter + dir + "/*", "dev.datahub.jdbc.Bridge"],
          {
            cwd,
            input: JSON.stringify({ action: "driver", profile }),
            encoding: "utf8",
            timeout: 10000,
          },
        );
        assert.equal(status, 0, error?.message);
        return JSON.parse(stdout);
      }
      if (kind === "oracle") {
        assert.equal(info.driverClass, "oracle.jdbc.OracleDriver");
        assert.ok(probe("sid", "ORCL").driver);
        assert.ok(probe("service", "orcl.example.com").driver);
        assert.ok(probe("sid", "").error);
        assert.ok(probe("service", "orcl?x=1").error);
        assert.ok(probe("bad", "ORCL").error);
      } else {
        const result = probe("instance", "example");
        assert.ok(result.driver, result.error);
      }
    },
  );
}
test("JDBC 在联网前拒绝危险命令", () => {
  for (const text of [
    "DROP TABLE foo",
    "DELETE FROM foo",
    "SELECT 1; DELETE FROM foo",
    "SELECT * INTO tmp FROM t",
    "SELECT custom_proc()",
    "SELECT nextval(1)",
    "WITH items AS (DELETE FROM demo RETURNING *) SELECT * FROM items",
    "EXPLAIN ANALYZE SELECT 1",
    "SELECT 'delete'; DROP TABLE demo",
    "SELECT $$update$$",
  ]) {
    const { stdout } = spawnSync(
      java,
      [
        "-cp",
        "lib/*" + delimiter + "drivers/postgres/*",
        "dev.datahub.jdbc.Bridge",
      ],
      {
        cwd,
        input: JSON.stringify({
          action: "query",
          profile: {
            kind: "postgres",
            host: "127.0.0.1",
            port: 1234,
            database: "example",
          },
          text,
        }),
        encoding: "utf8",
        timeout: 10000,
      },
    );
    assert.match(
      JSON.parse(stdout).error,
      /仅允许单条 SELECT|尚未开放该函数|美元引号/,
    );
  }
});

test("金仓目录按模式隔离并在连接后切换 search_path", () => {
  const classes = mkdtempSync(join(tmpdir(), "opshub-schema-catalog-"));
  try {
    const sources = [
      "tests/SchemaCatalogFixture.java",
      "jdbc-service/src/main/java/dev/datahub/jdbc/Queries.java",
      "jdbc-service/src/main/java/dev/datahub/jdbc/Target.java",
      "jdbc-service/src/main/java/dev/datahub/jdbc/SqlGuard.java",
    ];
    const compiled = spawnSync(
      "javac",
      ["--release", "17", "-encoding", "UTF-8", "-cp", cwd + "/lib/*", "-d", classes, ...sources],
      { encoding: "utf8" },
    );
    assert.equal(compiled.status, 0, compiled.stderr);
    const verified = spawnSync(
      "java",
      ["-cp", classes + delimiter + cwd + "/lib/*", "dev.datahub.jdbc.SchemaCatalogFixture"],
      { encoding: "utf8", timeout: 10000 },
    );
    assert.equal(verified.status, 0, verified.stderr || verified.stdout);
  } finally {
    rmSync(classes, { recursive: true, force: true });
  }
});
