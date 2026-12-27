// 只解释静态连接字段，不展开 Include、变量、命令或通配符。
export function parseHosts(text: string) {
  const hosts: { name: string; host: string; port: number; user: string }[] =
    [];
  let skipped = 0;
  const part = /^[a-z0-9_][a-z0-9_.-]{0,252}$/i;
  const lines = text
    .split(/\r?\n/)
    .map((line) => line.replace(/#.*/, "").trim());
  if (lines.some((l) => /^(include|match)(?:\s|=)/i.test(l)))
    throw Error("含 Include 或 Match，请先选取独立的 Host 配置文件");
  const blocks = lines.join("\n").split(/^host(?:\s+|=)/im);
  const globals = blocks.shift()!;
  for (const block of blocks) {
    const [names, ...body] = block.split("\n");
    const opts = new Map<string, string>();
    for (const line of [globals, ...body].join("\n").split("\n")) {
      const m = line.match(/^(\w+)(?:\s*=\s*|\s+)(.+)$/);
      if (m && !opts.has(m[1].toLowerCase()))
        opts.set(m[1].toLowerCase(), m[2].trim().replace(/^"(.*)"$/, "$1"));
    }
    if (names.includes("*") || /[?!]/.test(names)) {
      if (
        [...opts.keys()].some((k) =>
          ["port", "hostname", "user", "proxyjump", "proxycommand"].includes(k),
        )
      )
        throw Error("通配配置会影响连接地址，请单独选择具体主机配置");
      skipped++;
      continue;
    }
    for (const name of names.trim().split(/\s+/)) {
      const host = opts.get("hostname") ?? name,
        user = opts.get("user") ?? "",
        port = Number(opts.get("port") ?? 22);
      if (
        !part.test(host) ||
        !part.test(user) ||
        !part.test(name) ||
        name.length > 64 ||
        !Number.isInteger(port) ||
        port < 1 ||
        port > 65535 ||
        opts.has("proxyjump") ||
        opts.has("proxycommand") ||
        hosts.some((h) => h.name === name)
      ) {
        skipped++;
        continue;
      }
      hosts.push({ name, host, user, port });
    }
  }
  if (hosts.length > 100) throw Error("每次最多导入 100 台");
  return { hosts, skipped };
}
