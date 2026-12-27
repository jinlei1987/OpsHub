<script setup lang="ts">
import { computed, ref } from "vue";
import type { RecordPoint } from "../../stores/monitoring";
const props = defineProps<{ points: RecordPoint[]; labels: string[] }>();
const hours = ref(24);
const data = computed(() =>
  props.points.filter((p) => p.at >= Date.now() - hours.value * 3600000),
);
const charts = computed(() =>
  props.labels.map((name, i) => {
    const rows = data.value,
      first = rows[0]?.at,
      last = rows.at(-1)?.at ?? 0;
    const max = Math.max(0, ...rows.map((r) => r.values[i] ?? 0));
    const path = rows
      .map((r, k) => {
        const v = r.values[i],
          prev = rows[k - 1];
        if (v == null) return "";
        return (
          (!prev || prev.values[i] == null || r.at - prev.at > 180000
            ? "M"
            : "L") +
          (((r.at - first) * 300) / Math.max(1, last - first)).toFixed(1) +
          " " +
          (46 - (44 * v) / Math.max(1, max)).toFixed(1) +
          "h0.1"
        );
      })
      .join(" ");
    return { name, path, max, last: rows.at(-1)?.values[i] };
  }),
);
</script>
<template>
  <div class="op-line">
    <select v-model.number="hours" aria-label="历史区间">
      <option :value="1">1 小时</option>
      <option :value="24">24 小时</option>
      <option :value="168">7 天</option>
    </select>
    <small
      >{{ data.length }} 次采样 ·
      {{
        data.length
          ? new Date(data[0].at).toLocaleString() +
            " — " +
            new Date(data.at(-1)!.at).toLocaleString()
          : "等待采样"
      }}</small
    >
  </div>
  <div class="charts">
    <section v-for="c in charts" :key="c.name">
      <small>{{ c.name }}</small
      ><strong>{{ c.last ?? "—" }}</strong>
      <svg viewBox="0 0 300 48" role="img" :aria-label="c.name">
        <path
          :d="c.path"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
        />
      </svg>
      <small>峰值 {{ c.path ? c.max : "—" }}</small>
    </section>
  </div>
</template>
<style scoped>
.charts {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12em), 1fr));
  gap: var(--pad);
  margin-block: var(--pad);
}
section {
  background: var(--wash);
  padding: var(--pad);
  font-variant-numeric: tabular-nums;
}
strong {
  float: right;
}
svg {
  display: block;
  width: 100%;
  color: var(--accent);
  margin-block: var(--gap);
}
small {
  color: var(--secondary);
}
</style>
