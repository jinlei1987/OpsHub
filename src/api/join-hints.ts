export function sourcesOf(code: string) {
  return Array.from(
    code.matchAll(
      /\b(?:from|join)\s+([\w$."\x60]+)(?:\s+(?:as\s+)?(?!(?:where|left|right|full|inner|cross|group|order|on|join|limit|having|union|offset)\b)([\w$]+))?/gi,
    ),
  );
}
export function joinHints(
  tables: RegExpMatchArray[],
  edges: string[][],
  schema: string,
  kind: string,
) {
  const last = tables.at(-1);
  if (!last) return [];
  const q = kind === "mysql" ? String.fromCharCode(96) : '"';
  const groups = new Map<string, string[]>();
  for (const [s, t, c, rs, rt, rc, fk] of edges) {
    const match = (r: RegExpMatchArray, a: string, b: string) =>
      r[1].replace(/["\x60]/g, "") === a + "." + b ||
      (schema === a && r[1].replace(/["\x60]/g, "") === b);
    const field = (r: RegExpMatchArray, n: string) =>
      (r[2] || r[1]) + "." + q + n.replaceAll(q, q + q) + q;
    for (const other of tables.slice(0, -1)) {
      for (const [a, b] of [
        [other, last],
        [last, other],
      ]) {
        if (!match(a, s, t) || !match(b, rs, rt)) continue;
        const k = JSON.stringify([s, t, fk, a.index, b.index]);
        groups.set(k, [
          ...(groups.get(k) || []),
          field(a, c) + " = " + field(b, rc),
        ]);
      }
    }
  }
  return [...groups.values()].map((v) => v.join(" AND "));
}
