export type Reading = number | undefined;
export type Point = {
  cpu: Reading;
  memory: Reading;
  disk: Reading;
  rx: Reading;
  tx: Reading;
};
export type Counters = {
  total: number;
  idle: number;
  rx: number;
  tx: number;
  at: number;
};
export function ratio(used: number, total: number): Reading {
  if (
    !Number.isFinite(used) ||
    !Number.isFinite(total) ||
    total <= 0 ||
    used < 0 ||
    used > total
  )
    return;
  return Math.round((1000 * used) / total) / 10;
}
export function format(n: number) {
  return String(Number(n.toFixed(n < 10 ? 2 : 1)));
}
export function rateLabel(bytes: Reading, initial: boolean) {
  if (bytes === undefined) return initial ? "采样中" : "—";
  const level =
    bytes < 1024
      ? 0
      : Math.min(3, Math.floor(Math.log(bytes) / Math.log(1024)));
  return (
    format(bytes / 1024 ** level) +
    " " +
    ["B/s", "KiB/s", "MiB/s", "GiB/s"][level]
  );
}
export function readSample(text: string, previous?: Counters) {
  const lines = text.trim().split("\n");
  const sample = (key: string) =>
    lines
      .find((line) => line.startsWith(key + " "))
      ?.trim()
      .split(/\s+/)
      .slice(1)
      .map(Number) ?? [];
  const [total, idle] = sample("cpu"),
    [ram, available] = sample("mem"),
    [size, used] = sample("disk"),
    [rx, tx] = sample("net");
  const at = performance.now();
  // CPU 和流量必须通过两次有效的累计值计算，断点、计数器回退均不补零。
  const prev = previous;
  const rate = (value: number, key: "rx" | "tx"): Reading => {
    if (!prev || at <= prev.at || value < prev[key]) return;
    const bytes = ((value - prev[key]) * 1000) / (at - prev.at);
    return Number.isFinite(bytes) ? bytes : undefined;
  };
  const cpu =
    prev && idle >= prev.idle
      ? ratio(total - prev.total - (idle - prev.idle), total - prev.total)
      : undefined;
  const point: Point = {
    cpu,
    memory: ratio(ram - available, ram),
    disk: ratio(used, size),
    rx: rate(rx, "rx"),
    tx: rate(tx, "tx"),
  };
  return {
    point,
    counters: { total, idle, rx, tx, at },
    lines,
    ram,
    available,
    used,
    size,
    load: sample("load").join(" / "),
  };
}
