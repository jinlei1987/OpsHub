import type { Result } from "./client";
import { isSensitiveName } from "./privacy";
const primary = (r: Result) =>
  r.columns.flatMap((name, i) =>
    r.fields?.some((f) => f.primary && f.name === name) ? [i] : [],
  );
export function cellChanges(prev: Result, next: Result) {
  const changed = new Set<string>(),
    pk = primary(next);
  if (JSON.stringify(prev.columns) !== JSON.stringify(next.columns))
    return changed;
  const key = (row: Result["rows"][0], i: number) =>
    pk.length ? JSON.stringify(pk.map((j) => row[j])) : String(i);
  const old = new Map(prev.rows.map((row, i) => [key(row, i), row]));
  next.rows.forEach((row, i) => {
    const before = old.get(key(row, i));
    row.forEach((v, j) => {
      if (before?.[j] !== v) changed.add(i + "/" + j);
    });
  });
  return changed;
}
export function copyStatements(
  r: Result,
  object: string,
  engine: string,
  ids: number[],
  cols: number[],
  mode: string,
  j: number,
) {
  if (
    !["UPDATE", "DELETE", "WHERE IN"].includes(mode) ||
    !["mysql", "postgres"].includes(engine) ||
    !object ||
    /[\x00-\x1f]/.test(object)
  )
    throw Error("不支持的语句或对象");
  if (!ids.length || ids.length > 1000) throw Error("请选择 1 至 1000 行");
  const q = engine === "mysql" ? String.fromCharCode(96) : '"',
    quote = (s: string) => q + s.replaceAll(q, q + q) + q;
  const table = object.split(".").map(quote).join("."),
    name = (k: number) => quote(r.columns[k]),
    pk = primary(r);
  function literal(i: number, k: number) {
    const v = r.rows[i][k];
    if (
      isSensitiveName(r.columns[k]) ||
      isSensitiveName(r.originals?.[k] || "") ||
      v === undefined ||
      (v !== null && /[\\\x00-\x1f]|\*{4}/.test(v))
    )
      throw Error("所选字段含敏感值或特殊字符");
    return v === null ? "NULL" : "'" + v.replaceAll("'", "''") + "'";
  }
  if (mode === "WHERE IN") {
    const values = new Set(ids.map((i) => literal(i, j))),
      nullable = values.delete("NULL");
    return (
      "WHERE (" +
      [
        values.size ? name(j) + " IN (" + [...values].join(", ") + ")" : "",
        nullable ? name(j) + " IS NULL" : "",
      ]
        .filter(Boolean)
        .join(" OR ") +
      ")"
    );
  }
  if (!pk.length || pk.length !== r.fields?.filter((f) => f.primary).length)
    throw Error("需要完整主键");
  const fields = cols.filter(
    (k) =>
      !pk.includes(k) &&
      r.fields?.some(
        (f) => f.name === r.columns[k] && f.editable && !f.generated,
      ),
  );
  if (mode === "UPDATE" && !fields.length)
    throw Error("请选择可编辑的非主键字段");
  return ids
    .map((i) => {
      const eq = (k: number) => name(k) + " = " + literal(i, k);
      if (pk.some((k) => r.rows[i][k] === null)) throw Error("主键不能为空");
      const prefix =
        mode === "UPDATE"
          ? "UPDATE " + table + " SET " + fields.map(eq).join(", ")
          : "DELETE FROM " + table;
      return prefix + " WHERE " + pk.map(eq).join(" AND ") + ";";
    })
    .join("\n");
}
