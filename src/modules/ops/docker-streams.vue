<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Checkbox as ACheckbox } from "ant-design-vue";
import { Loader2 } from "lucide-vue-next";
import {
  type Container,
  request,
  extendLogs,
  scrub,
  logCursor,
} from "./docker-client";
import DockerLogs from "./docker-logs.vue";
const props = defineProps<{
  scope: string;
  assetId: string;
  rows: Container[];
  initial: string[];
  visible: boolean;
}>();
const start = ref(""),
  end = ref(""),
  period = ref<{ since: string; until: string }>(),
  rangeError = ref("");
const later = ref<string[]>([]);
function page(back: boolean) {
  const range = period.value;
  if (!range || busy.value) return;
  const stamp = logs.value.match(
    /^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d{1,9}))?Z /m,
  );
  let until = "";
  if (back) {
    if (!stamp) {
      rangeError.value = "当前页无可用于翻页的日志时间";
      return;
    }
    until = stamp[1] + "." + (stamp[2] || "").padEnd(9, "0") + "Z";
    if (until <= range.since.replace("Z", "000000Z") || until === range.until) {
      rangeError.value = "已到起点或同时间戳日志过多";
      return;
    }
    later.value.push(range.until);
  } else until = later.value.pop() || "";
  if (!until) return;
  rangeError.value = "";
  period.value = { ...range, until };
  data.value = {};
  errors.value = {};
}
function setRange(live = false) {
  rangeError.value = "";
  const a = new Date(start.value),
    b = new Date(end.value);
  if (!live && !(b > a)) {
    rangeError.value = "请填写有效的起止时间，结束时间须晚于开始时间";
    return;
  }
  later.value = [];
  period.value = live
    ? undefined
    : { since: a.toISOString(), until: b.toISOString() };
  paused.value = false;
  data.value = {};
  errors.value = {};
  refresh.value++;
}
const selected = ref(props.initial.slice(0, 32)),
  filter = ref(""),
  paused = ref(false),
  refresh = ref(0),
  busy = ref(false);
const data = ref<Record<string, string>>({}),
  errors = ref<Record<string, string>>({});
const filtered = computed(() =>
  props.rows.filter((r) =>
    (r.compose + " " + r.name)
      .toLowerCase()
      .includes(filter.value.trim().toLowerCase()),
  ),
);
const sources = computed(() =>
  props.rows.filter((r) => selected.value.includes(r.id)),
);
const logs = computed(() => {
  const lines: { date: string; text: string }[] = [];
  for (const r of sources.value) {
    const raw = data.value[r.id];
    if (!raw) continue;
    const sourceName = scrub(r.name);
    for (const line of raw.split("\n")) {
      const stamp = line.match(/^(\d{4}-\S+Z) /)?.[1] || "";
      if (!line) continue;
      lines.push({
        date: stamp,
        text:
          (stamp ? stamp + " " : "") +
          "[" +
          sourceName +
          "] " +
          (stamp ? line.slice(stamp.length + 1) : line),
      });
    }
  }
  return lines
    .sort((a, b) => (a.date < b.date ? -1 : a.date > b.date ? 1 : 0))
    .slice(-2000)
    .map((r) => r.text)
    .join("\n");
});
// 每个容器独立游标。同一轮限制并发，切换标签、暂停和改变选择后丢弃旧响应。
watch(
  [sources, paused, refresh, () => props.visible, period],
  ([rows, hold, manual, visible, range], old, cleanup) => {
    let active = true,
      timer: ReturnType<typeof setTimeout> | undefined;
    cleanup(() => {
      active = false;
      clearTimeout(timer);
    });
    busy.value = false;
    for (const id of Object.keys(data.value))
      if (!selected.value.includes(id)) delete data.value[id];
    if (!visible || !rows.length || (hold && manual === old?.[2])) return;
    async function poll() {
      busy.value = true;
      const queue = rows.slice();
      const nextData: Record<string, string> = range ? {} : { ...data.value };
      const nextErrors: Record<string, string> = {};
      async function worker() {
        while (active && queue.length) {
          const { id } = queue.shift()!;
          const prev = data.value[id] || "";
          try {
            const next = await request<{ logs: string }>(
              props.assetId,
              "logs",
              id,
              range ?? { since: logCursor(prev) },
            );
            if (!active) return;
            nextData[id] = range
              ? scrub(next.logs)
                  .split("\n")
                  .filter(
                    (line) =>
                      !later.value.length || line.split(" ")[0] !== range.until,
                  )
                  .join("\n")
              : extendLogs(prev, scrub(next.logs));
          } catch (e) {
            if (active) nextErrors[id] = scrub(String(e));
          }
        }
      }
      await Promise.all(
        Array.from({ length: Math.min(3, rows.length) }, worker),
      );
      if (!active) return;
      data.value = nextData;
      errors.value = nextErrors;
      busy.value = false;
      if (!hold && !range) timer = setTimeout(poll, 2000);
    }
    void poll();
  },
  { immediate: true },
);
</script>
<template>
  <div class="docker-layout">
    <aside class="docker-list">
      <input
        class="op-text"
        type="search"
        v-model="filter"
        aria-label="筛选日志来源"
        placeholder="搜索项目、容器"
      />
      <div class="op-line">
        <button @click="selected = filtered.slice(0, 32).map((c) => c.id)">
          选中筛选结果</button
        ><button @click="selected = []">清空</button>
      </div>
      <div v-for="c in filtered" :key="c.id" class="source">
        <a-checkbox
          :checked="selected.includes(c.id)"
          :disabled="selected.length >= 32 && !selected.includes(c.id)"
          @change="
            selected = selected.includes(c.id)
              ? selected.filter((id) => id !== c.id)
              : [...selected, c.id]
          "
          >{{ scrub(c.name) }}</a-checkbox><small>{{
          scrub(c.compose || "独立容器")
        }}</small>
      </div>
    </aside>
    <div class="container-detail">
      <div class="op-line">
        <h2>日志中心</h2>
        <small
          >{{ sources.length }} / 32 个来源 ·
          {{ period ? "历史时间线" : paused ? "已暂停" : "每轮间隔 2 秒" }} ·
          最近 2000 行</small
        ><Loader2 v-if="busy" class="op-loader" />
      </div>
      <div class="op-line range">
        <label
          >从 <input type="datetime-local" step="1" v-model="start"
        /></label>
        <label>到 <input type="datetime-local" step="1" v-model="end" /></label>
        <button @click="setRange()">查询历史</button
        ><button v-if="period" @click="setRange(true)">返回实时</button>
        <template v-if="period"
          ><button :disabled="busy || !logs" @click="page(true)">
            更早一页</button
          ><small>第 {{ later.length + 1 }} 页</small
          ><button :disabled="busy || !later.length" @click="page(false)">
            较新一页
          </button></template
        >
        <small v-if="rangeError" role="alert">{{ rangeError }}</small>
        <small v-if="period"
          >{{ new Date(period.since).toLocaleString() }} 至
          {{ new Date(period.until).toLocaleString() }} · 本地时间</small
        >
      </div>
      <p
        v-for="c in sources.filter((c) => errors[c.id])"
        :key="c.id"
        role="alert"
        class="failure"
      >
        {{ scrub(c.name) }} · {{ errors[c.id] }}
      </p>
      <DockerLogs
        v-if="sources.length"
        :scope="scope"
        :logs="logs"
        :busy="busy"
        v-bind="period ? {} : { paused }"
        @pause="paused = !paused"
        @refresh="refresh++"
      />
      <p v-else>从左侧勾选容器，按时间合并日志。</p>
    </div>
  </div>
</template>
<style scoped>
.range {
  flex-wrap: wrap;
}
.range input {
  color: inherit;
  background: transparent;
  border: 1px solid var(--line);
  border-radius: var(--radius);
}

.source {
  padding: var(--gap);
  overflow-wrap: anywhere;
}
.source small {
  display: block;
  padding-left: var(--lg);
}
aside input {
  width: 100%;
}
.op-line {
  margin-block: var(--gap);
  flex-wrap: wrap;
}
.op-line button {
  width: auto;
}
.container-detail :deep(pre) {
  max-height: 65vh;
}
</style>
