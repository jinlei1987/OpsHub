import { defineStore } from "pinia";
import { computed, shallowRef, ref, watch, triggerRef } from "vue";
import { unlocked } from "../api/project-access";
import { backgroundRead } from "../api/client";
import { useOps } from "./ops";
import { mask } from "../api/privacy";

export const DAY = 86400000;
export type Metric = number | null;
export interface RecordPoint {
  at: number;
  id: string;
  env: string;
  kind:
    | "db"
    | "host"
    | "docker"
    | "site"
    | "release"
    | "event"
    | "catalog"
    | "size";
  values: Metric[];
  tag?: string;
  note?: string;
  warning?: boolean;
  rows?: string[][];
}
export type Scope = Pick<RecordPoint, "id" | "env">;

const bytes = (s: string) => new TextEncoder().encode(s).length;
export function retain(input: RecordPoint[], now: number) {
  const result: RecordPoint[] = [];
  let remaining = 5800000;
  for (let i = input.length - 1; i >= 0 && result.length < 36000; i--) {
    const p = input[i];
    if (p.at < now - 7 * DAY || p.at > now + 60000) continue;
    const size = bytes(JSON.stringify(p)) + 1;
    if (size > remaining) break;
    remaining -= size;
    result.push(p);
  }
  return result.reverse();
}
export function rates(
  values: Metric[],
  at: number,
  prev?: RecordPoint,
): Metric[] {
  const seconds = (at - (prev?.at ?? at)) / 1000;
  return values.slice(0, 2).map((v, i) => {
    const before = prev?.values[i + 4],
      uptime = prev?.values[6];
    if (
      !prev ||
      seconds < 1 ||
      seconds > 180 ||
      v == null ||
      before == null ||
      v < before ||
      uptime == null ||
      values[4] == null ||
      uptime > values[4]
    )
      return null;
    return Math.round((100 * (v - before)) / seconds) / 100;
  });
}
export function forecast(points: RecordPoint[]) {
  const usable = points.filter(
    (p) => p.values[3] != null && p.values[4] != null,
  );
  const end = usable.at(-1);
  if (!end) return "等待磁盘采样";
  let start = usable.length - 1;
  while (
    start > 0 &&
    usable[start - 1].values[4] === end.values[4] &&
    usable[start].at - usable[start - 1].at < 180000
  )
    start--;
  const first = usable[start],
    span = end.at - first.at;
  if (span < 3600000) return "需要至少 1 小时连续采样";
  const free = end.values[3]!,
    growth = first.values[3]! - free;
  if (growth <= 0) return "空间未持续减少";
  const days = (free * span) / growth / DAY;
  return (
    "根盘按净增长预计 " + (days > 365 ? "> 365" : days.toFixed(1)) + " 天后写满"
  );
}
export function diffCatalog(a: string[][], b: string[][]) {
  const map = (r: string[][]) =>
    new Map(r.map((v) => [JSON.stringify(v.slice(0, 3)), v[3]]));
  const old = map(a),
    next = map(b);
  return [...new Set([...old.keys(), ...next.keys()])].flatMap((k) =>
    old.get(k) === next.get(k)
      ? []
      : [
          [
            ...JSON.parse(k),
            old.get(k) ?? "新增",
            next.get(k) ?? "已移除",
          ] as string[],
        ],
  );
}
export const useMonitoring = defineStore("monitoring", () => {
  const hub = useOps();
  const scope = computed(() =>
    unlocked.has(hub.project) ? hub.project : null,
  );
  const points = shallowRef<RecordPoint[]>([]),
    error = ref(""),
    ready = ref(false);
  let epoch = 0,
    timer: number | undefined,
    chain = Promise.resolve(),
    pending: RecordPoint[] = [];
  function schedule() {
    clearTimeout(timer);
    const gen = epoch,
      project = scope.value;
    if (project === null || !ready.value) return;
    timer = window.setTimeout(() => {
      points.value = retain(points.value, Date.now());
      const content = JSON.stringify(points.value);
      chain = chain.then(async () => {
        if (gen !== epoch) return;
        try {
          await backgroundRead("monitor_snapshot", { project, content });
          if (gen === epoch) error.value = "";
        } catch {
          if (gen === epoch)
            error.value = "监控历史写入失败，本次采样仅在内存中";
        }
      });
    }, 250);
  }
  async function load() {
    const gen = ++epoch,
      project = scope.value;
    clearTimeout(timer);
    pending = [];
    points.value = [];
    ready.value = false;
    error.value = "";
    if (project === null) return;
    try {
      await chain;
      if (gen !== epoch) return;
      const data = await backgroundRead<string | null>("monitor_snapshot", {
        project,
        content: null,
      });
      if (gen !== epoch) return;
      const old: RecordPoint[] = JSON.parse(data || "[]");
      if (!Array.isArray(old)) throw Error();
      points.value = retain([...old, ...pending], Date.now());
      ready.value = true;
      if (pending.length || old.length !== points.value.length) schedule();
      pending = [];
    } catch {
      if (gen === epoch) error.value = "历史读取失败，已停止覆盖，请重试";
    }
  }
  watch(scope, load, { immediate: true, flush: "sync" });
  function add(project: string, record: Omit<RecordPoint, "at">) {
    if (project !== scope.value) return;
    const point = { ...record, at: Date.now() };
    if (bytes(JSON.stringify(point)) > 1500000)
      throw Error("快照过大，无法保存");
    if (!ready.value) {
      if (pending.length < 100) pending.push(point);
      return;
    }
    points.value.push(point);
    triggerRef(points);
    schedule();
  }
  function series(t: Scope, kind: RecordPoint["kind"], tag?: string) {
    return points.value.filter(
      (p) =>
        p.id === t.id &&
        p.env === t.env &&
        p.kind === kind &&
        (tag === undefined || tag === p.tag) &&
        p.at >= Date.now() - 7 * DAY,
    );
  }
  function metrics(project: string, t: Scope, row: string[]) {
    const values = row.map((v) =>
      v !== "" && Number.isFinite(+v) ? +v : null,
    );
    const prev = series(t, "db").at(-1);
    if (prev && Date.now() - prev.at < 1000) return;
    const [qps, tps] = rates(values, Date.now(), prev);
    const locks = values[3];
    add(project, {
      id: t.id,
      env: t.env,
      kind: "db",
      values: [qps, tps, values[2], locks, values[0], values[1], values[4]],
      note:
        locks && !prev?.values[3]
          ? "检测到锁等待"
          : locks === 0 && prev?.values[3]
            ? "锁等待已解除"
            : undefined,
      warning: !!locks,
    });
  }
  function notice(
    project: string,
    t: Scope,
    note: string,
    warning = false,
    tag?: string,
  ) {
    add(project, {
      id: t.id,
      env: t.env,
      kind: "event",
      note: mask(note),
      warning,
      values: [],
      tag,
    });
  }
  return { points, ready, error, load, series, add, metrics, notice };
});
