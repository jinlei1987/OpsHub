<script setup lang="ts">
import { ref, computed } from "vue";
import { useMonitoring, type RecordPoint } from "../../stores/monitoring";
import { useOps } from "../../stores/ops";
import { useSites } from "../../stores/sites";
import { mask } from "../../api/privacy";
import MetricHistory from "./metric-history.vue";
const props = defineProps<{ env: string }>();
const monitor = useMonitoring(),
  hub = useOps(),
  sites = useSites();
const releases = computed(() =>
  monitor.points
    .filter(
      (p) =>
        p.kind === "release" &&
        p.env === props.env &&
        hub.assets.some((a) => a.id === p.id && a.env === props.env),
    )
    .reverse(),
);
const selected = ref(0),
  site = ref(""),
  minutes = ref(15);
const release = computed(
  () =>
    releases.value.find((p) => p.at === selected.value) ?? releases.value[0],
);
const available = computed(() =>
  sites.sites.filter((s) => s.env === props.env),
);
const series = computed(() =>
  release.value
    ? monitor.series(release.value, "docker", release.value.tag)
    : [],
);
function mean(data: RecordPoint[], i: number, errors = false) {
  const numbers = data.flatMap((p) =>
    p.values[i] == null
      ? []
      : [
          errors
            ? Number(!p.values[i] || p.values[i]! >= 400) * 100
            : p.values[i]!,
        ],
  );
  return numbers.length
    ? (numbers.reduce((n, v) => n + v, 0) / numbers.length).toFixed(2) +
        " (" +
        numbers.length +
        ")"
    : "—";
}
const comparison = computed(() => {
  const r = release.value;
  if (!r) return [];
  const s = available.value.find((a) => a.id === site.value);
  const website = s ? monitor.series(s, "site") : [];
  const values = (data: RecordPoint[], i: number, errors = false) =>
    [true, false].map((before) =>
      mean(
        data.filter(
          (p) =>
            Math.abs(p.at - r.at) <= minutes.value * 60000 &&
            p.at < r.at === before,
        ),
        i,
        errors,
      ),
    );
  return [
    ["CPU %", ...values(series.value, 0)],
    ["内存 MiB", ...values(series.value, 2)],
    ["探测失败率 %", ...values(website, 0, true)],
    [
      "响应 ms",
      ...values(
        website.filter((p) => p.values[0]),
        1,
      ),
    ],
  ];
});
</script>
<template>
  <small
    >按同一引擎和容器名对比发布前后均值，括号内为样本数。手动关联同环境网站，可对比探测失败率和响应时间。</small
  >
  <template v-if="release">
    <select
      :value="release.at"
      aria-label="发布记录"
      @change="selected = Number(($event.target as HTMLSelectElement).value)"
    >
      <option v-for="r in releases" :key="r.at" :value="r.at">
        {{ new Date(r.at).toLocaleString() }} ·
        {{ mask(hub.assets.find((a) => a.id === r.id)?.name || "") }} ·
        {{ mask(r.note || "") }}
      </option>
    </select>
    <div class="op-line">
      <select v-model.number="minutes" aria-label="对比区间">
        <option v-for="m in [5, 15, 30, 60]" :key="m" :value="m">
          前后各 {{ m }} 分钟
        </option>
      </select>
      <select v-model="site" aria-label="关联检查">
        <option value="">选择网站</option>
        <option v-for="s in available" :key="s.id" :value="s.id">
          {{ mask(s.address) }}
        </option>
      </select>
    </div>
    <table>
      <thead>
        <tr>
          <th>指标</th>
          <th>发布前</th>
          <th>发布后</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="row in comparison" :key="row[0]">
          <td v-for="(v, i) in row" :key="i">{{ v }}</td>
        </tr>
      </tbody>
    </table>
    <MetricHistory :points="series" :labels="['CPU %', '内存 %', '内存 MiB']" />
  </template>
  <p v-else>开启 Docker 巡检，使用「更新与回滚」发布后可查看对比。</p>
</template>
<style scoped>
th,
td {
  text-align: right;
  padding: var(--pad);
  border-bottom: 1px solid var(--line);
}
th:first-child,
td:first-child {
  text-align: left;
}
</style>
