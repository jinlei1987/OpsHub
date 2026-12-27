<script setup lang="ts">
import { computed, nextTick } from "vue";
import {
  Activity,
  ArrowUpRight,
  AlertCircle,
  HardDrive,
} from "lucide-vue-next";
import { useInspection } from "../../stores/inspection";
import { useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { names } from "../../api/client";
import { mask } from "../../api/privacy";
const props = defineProps<{
  env: string;
  checks: Record<string, { ok?: boolean }>;
}>();
const hub = useOps(),
  ws = useWorkspace(),
  poll = useInspection();
const targets = computed(() =>
  poll.targets.filter((t) => !props.env || t.env === props.env),
);
const stats = computed(() => {
  const hosts = targets.value.filter((t) => t.kind === "ssh");
  const online = hosts.filter((t) =>
    hub.shells.some((h) => h.assetId === t.id),
  ).length;
  const dbs = targets.value.filter((t) => t.kind === "database");
  const checks = dbs.map(
    (t) => poll.samples[t.id]?.reachable ?? props.checks[t.id]?.ok,
  );
  const engines = targets.value.filter((t) => t.kind === "docker");
  const rows = engines
    .map((e) => poll.samples[e.id])
    .filter((s) => s?.containers !== undefined);
  const disks = hosts
    .map((t) => ({ name: t.name, data: poll.samples[t.id] }))
    .filter((s) => s.data?.disk !== undefined)
    .sort((a, b) => b.data.disk! - a.data.disk!);
  return {
    hosts: hosts.length,
    online,
    db: dbs.length,
    ok: checks.filter((x) => x).length,
    failed: checks.filter((x) => x === false).length,
    unchecked: checks.filter((x) => x === undefined).length,
    engines: engines.length,
    reported: rows.length,
    total: rows.reduce((n, s) => n + s.containers!, 0),
    running: rows.reduce((n, s) => n + s.running!, 0),
    bad: rows.reduce((n, s) => n + (s.bad?.length || 0), 0),
    disk: disks[0],
  };
});
const items = computed(() =>
  poll.incidents
    .flatMap((i) => {
      const t = targets.value.find((t) => t.id === i.id);
      return t ? [{ ...i, t }] : [];
    })
    .slice(0, 6),
);
async function visit(item: (typeof items.value)[number]) {
  const { t, bad } = item;
  if (t.kind === "database") {
    const c = ws.saved.find((c) => c.id === t.id);
    if (!c) return;
    const project = hub.project;
    if (!ws.catalogs[t.id]) await ws.connect(c);
    if (!ws.catalogs[t.id] || hub.project !== project || hub.page !== "home")
      return;
    ws.create(c.id);
    await nextTick();
    if (
      ws.current.id === t.id &&
      ["mysql", "postgres"].includes(c.profile.kind)
    )
      hub.diagnosticTarget = t.id;
  } else {
    const a = hub.assets.find((a) => a.id === t.id);
    if (!a) return;
    hub.open(a);
    if (bad?.length) hub.logTarget = { engine: t.id, ids: bad };
  }
}
</script>
<template>
  <section v-if="targets.length" class="overview op-group">
    <header class="op-line">
      <Activity /><strong class="op-grow">运维概览</strong
      ><small
        >巡检已选
        {{
          targets.filter((t) => poll.enabled.includes(t.id)).length
        }}
        项</small
      >
      <button
        :disabled="poll.busy || !poll.enabled.length"
        @click="poll.poll()"
      >
        {{ poll.busy ? "巡检中…" : "刷新巡检" }}
      </button>
    </header>
    <div class="metrics">
      <div>
        SSH 在线<strong>{{ stats.online }} / {{ stats.hosts }}</strong
        ><small>{{ stats.hosts - stats.online }} 台未连接</small>
      </div>
      <div>
        数据库可达<strong>{{ stats.ok }} / {{ stats.db }}</strong
        ><small :class="{ failure: stats.failed }"
          >{{ stats.failed }} 异常 · {{ stats.unchecked }} 未检测</small
        >
      </div>
      <div>
        运行中容器<strong>{{
          stats.reported ? stats.running + " / " + stats.total : "—"
        }}</strong
        ><small :class="{ failure: stats.bad }"
          >{{ stats.reported }} / {{ stats.engines }} 引擎已采样{{
            stats.reported ? " · " + stats.bad + " 异常" : ""
          }}</small
        >
      </div>
      <div>
        最高根盘用量<strong>{{
          stats.disk ? stats.disk.data.disk + "%" : "—"
        }}</strong
        ><small v-if="stats.disk"
          >{{ mask(stats.disk.name) }} · 剩余
          {{ ((stats.disk.data.free || 0) / 1048576).toFixed(1) }} GiB</small
        ><small v-else>等待在线主机采样</small>
      </div>
    </div>
    <div class="op-line"><HardDrive /><b>最近异常与恢复</b></div>
    <small v-if="!items.length">{{
      poll.enabled.length
        ? "当前筛选下暂无异常记录"
        : "在「自动巡检」中勾选资源后，显示本次运行的状态变化。"
    }}</small>
    <button
      v-for="(i, k) in items"
      :key="k"
      class="op-line incident"
      @click="visit(i)"
    >
      <AlertCircle :class="i.warning ? 'failure' : 'success'" /><small
        >{{ i.at }} · {{ names[i.t.env] }}</small
      ><b>{{ mask(i.t.name) }}</b
      ><span class="op-grow">{{ mask(i.warning) || "已恢复" }}</span
      ><ArrowUpRight />
    </button>
  </section>
</template>
<style scoped>
.overview {
  display: grid;
  gap: var(--pad);
  padding: var(--lg);
  margin-bottom: var(--pad);
}
.overview small,
.metrics {
  color: var(--secondary);
  font-size: var(--small);
}
.metrics {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 11em), 1fr));
  gap: var(--pad);
  padding: var(--pad) 0;
  border-block: 1px solid var(--line);
}
.metrics div {
  display: grid;
  gap: var(--sm);
  overflow-wrap: anywhere;
}
.metrics strong {
  color: var(--ink);
  font-size: var(--op-size);
  font-variant-numeric: tabular-nums;
}
.incident {
  justify-content: flex-start;
  text-align: left;
  white-space: normal;
  height: auto;
  overflow-wrap: anywhere;
}
</style>
