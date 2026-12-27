<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Modal as AModal } from "ant-design-vue";
import { MonitorCheck } from "lucide-vue-next";
import { api, names } from "../../api/client";
import { mask } from "../../api/privacy";
import { useOps } from "../../stores/ops";
import {
  readSample,
  rateLabel,
  type Point,
  type Counters,
} from "./host-sample";

const props = defineProps<{ env: string }>();
const hub = useOps(),
  open = ref(false),
  paused = ref(false);
const machines = computed(() =>
  hub.assets.flatMap((a) => {
    if (a.kind !== "ssh" || (props.env && a.env !== props.env)) return [];
    const shell = hub.shells.find((h) => h.assetId === a.id);
    return shell ? [{ a, session: shell.session }] : [];
  }),
);
type Stats = {
  history?: Point[];
  point?: Point;
  previous?: Counters;
  error?: boolean;
  time: string;
};
const stats = ref<Record<string, Stats>>({});
const columns = ["cpu", "memory", "disk"] as const;
const rank = ref<(typeof columns)[number]>("cpu");
const ranked = computed(() =>
  [...machines.value].sort(
    (a, b) =>
      (stats.value[b.session]?.point?.[rank.value] ?? -1) -
      (stats.value[a.session]?.point?.[rank.value] ?? -1),
  ),
);
function line(session: string) {
  const samples = stats.value[session]?.history || [];
  return samples
    .map(
      (p, i) =>
        (i * 100) / Math.max(1, samples.length - 1) +
        "," +
        (100 - (p[rank.value] ?? 0)),
    )
    .join(" ");
}
watch([open, paused, machines], ([visible, stop, hosts], _, cleanup) => {
  stats.value = Object.fromEntries(
    hosts.flatMap((h) =>
      stats.value[h.session] && visible
        ? [[h.session, stats.value[h.session]]]
        : [],
    ),
  );
  if (!visible || stop || !hosts.length) return;
  let active = true,
    timer: number | undefined;
  cleanup(() => {
    active = false;
    clearTimeout(timer);
  });
  async function sample() {
    const queue = [...hosts];
    async function worker() {
      while (active && queue.length) {
        const { session } = queue.shift()!;
        try {
          const raw = await api<string>("ssh_monitor", { session });
          if (!active) return;
          const { point, counters } = readSample(
            raw,
            stats.value[session]?.previous,
          );
          stats.value[session] = {
            point,
            history: [
              ...(stats.value[session]?.history || []).slice(-119),
              point,
            ],
            previous: counters,
            time: new Date().toLocaleTimeString(),
          };
        } catch {
          if (active)
            stats.value[session] = {
              history: stats.value[session]?.history,
              time: new Date().toLocaleTimeString(),
              error: true,
            };
        }
      }
    }
    await Promise.all(
      Array.from({ length: Math.min(4, hosts.length) }, worker),
    );
    if (active) timer = window.setTimeout(sample, 3000);
  }
  void sample();
});
</script>
<template>
  <button
    class="op-stroke"
    @click="
      paused = false;
      open = true;
    "
  >
    <MonitorCheck />主机大盘 · {{ machines.length }}
  </button>
  <a-modal
    v-model:open="open"
    title="多主机监控"
    :footer="null"
    width="78%"
    destroy-on-close
  >
    <div class="op-line">
      <strong class="op-grow"
        >{{ mask(hub.title) }} · {{ names[env] || "全部环境" }} ·
        {{ machines.length }} 台已连接</strong
      >
      <select aria-label="资源排行" v-model="rank">
        <option value="cpu">CPU 排行</option>
        <option value="memory">内存排行</option>
        <option value="disk">磁盘排行</option>
      </select>
      <button v-if="machines.length" @click="paused = !paused">
        {{ paused ? "继续采样" : "暂停采样" }}
      </button>
    </div>
    <p v-if="!machines.length" class="ops-note">
      当前范围没有已连接的 SSH 主机。双击服务器建立终端后再打开大盘。
    </p>
    <div v-else class="monitor-table">
      <table>
        <thead>
          <tr>
            <th>服务器</th>
            <th>CPU</th>
            <th>内存</th>
            <th>磁盘</th>
            <th>接收 ↓</th>
            <th>发送 ↑</th>
            <th>趋势 · 120 次</th>
            <th>最近采样</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="{ a, session } in ranked" :key="session">
            <th>
              {{ mask(a.name) }} <small>{{ names[a.env] }}</small>
            </th>
            <td v-if="!stats[session]?.point" colspan="6">
              {{ stats[session]?.error ? "采样失败，等待重试" : "采样中…" }}
            </td>
            <template v-else>
              <td
                v-for="col in columns"
                :key="col"
                :class="{ hot: (stats[session]?.point?.[col] ?? 0) >= 85 }"
              >
                <template v-if="stats[session].point?.[col] !== undefined">
                  {{ stats[session].point?.[col] }}%
                  <meter
                    :value="stats[session].point?.[col]"
                    max="100"
                    low="75"
                    high="90"
                    optimum="0"
                  /> </template
                ><span v-else>—</span>
              </td>
              <td>{{ rateLabel(stats[session].point?.rx, false) }}</td>
              <td>{{ rateLabel(stats[session].point?.tx, false) }}</td>
              <td>
                <svg
                  viewBox="0 0 100 100"
                  preserveAspectRatio="none"
                  class="trend"
                >
                  <polyline
                    :points="line(session)"
                    stroke="currentColor"
                    fill="none"
                    stroke-width="2"
                    vector-effect="non-scaling-stroke"
                  />
                </svg>
              </td>
            </template>
            <td>{{ stats[session]?.time || "—" }}</td>
          </tr>
        </tbody>
      </table>
    </div>
  </a-modal>
</template>
<style scoped>
.hot {
  color: var(--red);
  font-weight: 700;
}
.trend {
  width: 8em;
  height: 2em;
  color: var(--accent);
}
.monitor-table {
  overflow: auto;
  max-height: 60vh;
  margin-top: var(--lg);
}
table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--font);
  font-variant-numeric: tabular-nums;
}
th,
td {
  text-align: right;
  white-space: nowrap;
  padding: var(--pad);
  border-bottom: 1px solid var(--line);
}
thead th {
  position: sticky;
  top: 0;
  background: var(--wash);
}
th:first-child {
  text-align: left;
}
small {
  color: var(--secondary);
}
meter {
  display: block;
  width: 100%;
  min-width: var(--op-preview);
}
</style>
