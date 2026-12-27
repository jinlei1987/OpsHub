import { test, expect } from "@playwright/test";
import type { Result } from "../src/api/client";
import { cellChanges, copyStatements } from "../src/api/grid-sql";
import { sourcesOf, joinHints } from "../src/api/join-hints";
import { codeOnly } from "../src/api/sql";
test("复合主键定位，高亮与 SQL 转义", () => {
  const columns = ["tenant", "id", "title"];
  const r = {
    columns,
    rows: [
      ["t", "1", "O'Brien"],
      ["t", "2", null],
    ],
    fields: columns.map((name, i) => ({
      name,
      primary: i < 2,
      editable: true,
    })),
  } as Result;
  expect([
    ...cellChanges(r, { ...r, rows: [r.rows[1], ["t", "1", "changed"]] }),
  ]).toEqual(["1/2"]);
  const sql = (mode: string) =>
    copyStatements(r, "public.items", "postgres", [0, 1], [2], mode, 2);
  expect(sql("UPDATE")).toContain(
    "\"title\" = 'O''Brien' WHERE \"tenant\" = 't' AND \"id\" = '1'",
  );
  expect(sql("DELETE")).toContain('DELETE FROM "public"."items" WHERE');
  expect(sql("WHERE IN")).toContain('"title" IS NULL');
  r.rows[0][2] = "******";
  expect(() => sql("UPDATE")).toThrow();
  r.fields = [];
  expect(() => sql("DELETE")).toThrow();
});
test("JOIN 匹配组合外键、别名、引用名称，避开注释和字符串", () => {
  const code = codeOnly(
    "SELECT 'from bogus' FROM \"orders\" o /* join fake */ JOIN public.users u ON ",
    true,
  );
  const tables = sourcesOf(code);
  expect(tables).toHaveLength(2);
  const edges = ["tenant", "owner"].map((name, i) => [
    "public",
    "orders",
    name,
    "public",
    "users",
    i ? "id" : "tenant",
    "users_fk",
  ]);
  expect(joinHints(tables, edges, "public", "postgres")).toEqual([
    'o."tenant" = u."tenant" AND o."owner" = u."id"',
  ]);
  expect(joinHints(tables, edges, "other", "postgres")).toEqual([]);
});
