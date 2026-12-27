import { useMonitoring } from "./monitoring";
import { sample as dockerSample } from "../modules/ops/docker-metrics";
import { defineStore } from "pinia";
import { computed, ref, watch, onScopeDispose } from "vue";
import { notification } from "ant-design-vue";
import { useWorkspace } from "./workspace";
import { useOps } from "./ops";
import { backgroundRead, names } from "../api/client";
import { unlocked } from "../api/project-access";
import { mask } from "../api/privacy";
import { readSample, type Counters } from "../modules/ops/host-sample";
import type { Container } from "../modules/ops/docker-client";

export const useInspection = defineStore("inspection", () => {
  const monitoring = useMonitoring(),
    hub = useOps(),
    ws = useWorkspace();
  const targets = computed(() => [
    ...ws.saved
      .filter((c) => hub.owner(c.id) === hub.project)
      .map((c) => ({
        id: c.id,
        kind: "database",
        name: c.profile.name,
        env: c.profile.env,
        profile: c.profile,
      })),
    ...hub.assets
      .filter((a) => a.kind === "docker" || a.kind === "ssh")
      .map((a) => ({
        id: a.id,
        kind: String(a.kind),
        name: a.name,
        env: a.env,
        profile: a,
      })),
  ]);
  const enabled = ref<string[]>([]),
    busy = ref(false),
    cpu = ref(90),
    disk = ref(90);
  type Sample = {
    disk?: number;
    free?: number;
    containers?: number;
    running?: number;
    bad?: string[];
    reachable?: boolean;
    unavailable?: boolean;
  };
  const samples = ref<Record<string, Sample>>({});
  const incidents = ref<
    { id: string; warning: string; at: string; bad?: string[] }[]
  >([]);
  const reports = ref<Record<string, { at: string; warning: string }>>({});
  const ready = computed(() => unlocked.has(hub.project));
  const history = new Map<
    string,
    { session: string; counters: Counters; hot: number }
  >();
  const started = new Map<string, number>();
  let token = 0,
    timer: number | undefined;
  function stop() {
    token++;
    clearTimeout(timer);
    history.clear();
    started.clear();
    busy.value = false;
    for (const id of Object.keys(reports.value))
      notification.close("inspect-" + id);
    reports.value = {};
    samples.value = {};
    incidents.value = [];
  }
  onScopeDispose(stop);
  watch(
    [() => hub.project, targets, ready],
    () => {
      enabled.value = [];
      stop();
    },
    { deep: true, flush: "sync" },
  );
  watch(
    enabled,
    () => {
      stop();
      if (ready.value && enabled.value.length) void poll();
    },
    { deep: true },
  );
  async function inspect(
    t: (typeof targets.value)[number],
    project: string,
    generation: number,
  ) {
    const { id, kind, env } = t;
    const warnings: string[] = [];
    delete samples.value[id];
    if (kind === "ssh") {
      const session = hub.shells.find((h) => h.assetId === id)?.session;
      if (!session) {
        history.delete(id);
        return "没有在线 SSH 终端，暂停采样";
      }
      const raw = await backgroundRead<string>("ssh_monitor", { session });
      if (generation !== token) return "";
      const prior = history.get(id),
        prev = prior?.session === session ? prior : undefined;
      const sample = readSample(raw, prev?.counters);
      const info = raw.match(/^disk (\d+) (\d+)(?: (\d+))?/m);
      samples.value[id] = {
        disk: sample.point.disk,
        free: info?.[3]
          ? Number(info[3])
          : info
            ? Math.max(0, Number(info[1]) - Number(info[2]))
            : undefined,
      };

      const point = sample.point;
      monitoring.add(project, {
        id,
        env,
        kind: "host",
        values: [
          point.cpu ?? null,
          point.memory ?? null,
          point.disk ?? null,
          samples.value[id].free ?? null,
          info ? Number(info[1]) : null,
          point.rx ?? null,
          point.tx ?? null,
        ],
      });
      const hot =
        (sample.point.cpu ?? 0) >= cpu.value ? (prev?.hot || 0) + 1 : 0;
      history.set(id, { session, counters: sample.counters, hot });
      if (hot >= 3) warnings.push("CPU 连续三次达到阈值");
      if ((sample.point.disk ?? 0) >= disk.value)
        warnings.push("磁盘已用 " + sample.point.disk + "%");
      if (sample.point.disk === undefined) warnings.push("无法取得磁盘用量");
    } else if (kind === "docker") {
      if (!started.has(id)) started.set(id, Date.now());
      const list = await backgroundRead<{ containers: Container[] }>(
        "docker_request",
        { id, action: "list", container: "", options: {} },
      );
      if (generation !== token) return "";
      const bad = list.containers.filter(
        (c) =>
          /unhealthy|exited \([1-9]/i.test(c.status) ||
          ["dead", "restarting"].includes(c.state),
      );
      samples.value[id] = {
        containers: list.containers.length,
        running: list.containers.filter((c) => c.state === "running").length,
        bad: bad.map((c) => c.id),
      };
      // 每个引擎只取一次用量快照。按完整 ID 关联，避免把旧容器的读数算在新容器上。
      const read = (action: string) =>
        backgroundRead<string[][]>("docker_request", {
          id,
          action,
          container: "",
          options: {},
        }).catch(() => null);
      const stats = await read("usageSnapshot");
      if (generation !== token) return "";
      const live = new Map(list.containers.map((c) => [c.id, c]));
      if (Array.isArray(stats)) {
        for (const [key, CPUPerc, MemPerc, MemUsage] of stats) {
          const c = live.get(key);
          if (!c || c.state !== "running") continue;
          const v = dockerSample([], {
            CPUPerc,
            MemPerc,
            MemUsage,
            NetIO: "",
            BlockIO: "",
          })[0];
          monitoring.add(project, {
            id,
            env,
            kind: "docker",
            tag: c.name,
            values: [v.values[0], v.values[1], v.memoryMiB],
          });
        }
      }
      const events = await read("eventWindow");
      if (generation !== token) return "";
      if (Array.isArray(events)) {
        const seen = new Set(
          monitoring.series(t, "event").map((p) => p.values[0]),
        );
        for (const [stamp, key, action, name] of events) {
          const time = Number(stamp.slice(0, -6));
          if (
            !live.has(key) ||
            !time ||
            time < (started.get(id) ?? 0) ||
            seen.has(time) ||
            !["die", "restart", "start", "oom", "stop"].includes(action)
          )
            continue;
          monitoring.add(project, {
            id,
            env,
            kind: "event",
            tag: key,
            values: [time],
            note: mask(name) + " · " + action,
            warning: ["oom", "die"].includes(action),
          });
        }
      }
      if (bad.length)
        warnings.push(
          "异常容器 " +
            bad.length +
            " 个 · " +
            bad
              .slice(0, 3)
              .map((c) => mask(c.name))
              .join("、"),
        );
    } else {
      try {
        await backgroundRead("resource_health", { id, kind, project, env });
      } catch {
        warnings.push("数据库连接检测失败");
      }
      if (generation !== token) return "";
      samples.value[id] = { reachable: !warnings.length };

      if (
        "database" in t.profile &&
        t.profile.database &&
        ["mysql", "postgres"].includes(t.profile.kind)
      ) {
        try {
          if (!warnings.length) {
            const metrics = await backgroundRead<{ rows: string[][] }>(
              "execute",
              {
                id,
                action: "diagnostic",
                text: "metrics",
                requestId: crypto.randomUUID(),
              },
            ).catch(() => null);
            if (generation !== token) return "";
            if (metrics?.rows?.[0])
              monitoring.metrics(project, t, metrics.rows[0]);
            else samples.value[id].unavailable = true;
          }
          const b = await backgroundRead<{
            success?: boolean;
            changed?: boolean;
          } | null>("backup_schedule", { id, action: "status" });
          if (b?.success === false) warnings.push("最近一次计划备份失败");
          if (b?.changed) warnings.push("备份目标已变化");
        } catch {
          warnings.push("备份计划无法核对");
        }
      }
    }
    return warnings.join(" · ");
  }
  async function poll() {
    if (!ready.value || busy.value || !enabled.value.length) return;
    clearTimeout(timer);
    const generation = token,
      project = hub.project;
    busy.value = true;
    try {
      for (const t of targets.value.filter((t) =>
        enabled.value.includes(t.id),
      )) {
        if (generation !== token || !ready.value) return;
        const warning = await inspect(t, project, generation).catch(
          () => "无法采集，请核对连接与权限",
        );
        if (generation !== token || !ready.value) return;
        const before = reports.value[t.id]?.warning;
        reports.value[t.id] = { at: new Date().toLocaleTimeString(), warning };
        if ((warning || before) && before !== warning) {
          monitoring.notice(
            project,
            t,
            warning || "巡检恢复",
            !!warning,
            samples.value[t.id]?.bad?.[0],
          );
          incidents.value = [
            {
              id: t.id,
              at: reports.value[t.id].at,
              warning,
              bad: samples.value[t.id]?.bad,
            },
            ...incidents.value,
          ].slice(0, 50);

          notification[warning ? "warning" : "success"]({
            key: "inspect-" + t.id,
            message: mask(hub.title + " · " + names[t.env] + " · " + t.name),
            description: warning || "检测已恢复",
          });
        }
      }
    } finally {
      if (generation === token) {
        busy.value = false;
        timer = window.setTimeout(poll, 60000);
      }
    }
  }
  return {
    samples,
    incidents,
    targets,
    enabled,
    reports,
    busy,
    ready,
    poll,
    cpu,
    disk,
  };
});
