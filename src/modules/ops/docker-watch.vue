<script setup lang="ts">
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { request, preview, scrub, type Container } from "./docker-client";
import { Input as AInput } from "ant-design-vue";
const props = defineProps<{
  assetId: string;
  visible: boolean;
  containers: Container[];
  target: string;
}>();
const paused = ref(false),
  checking = ref(false),
  busy = ref(false),
  error = ref(""),
  filter = ref(""),
  mode = ref("events");
const events = ref<string[][]>([]);
const visibleEvents = computed(() =>
  events.value.filter((r) =>
    r.join(" ").toLowerCase().includes(filter.value.toLowerCase()),
  ),
);
const states: Record<string, string> = {
  start: "启动",
  stop: "停止",
  die: "退出",
  restart: "重启",
  oom: "内存不足",
  create: "创建",
  destroy: "移除",
  rename: "改名",
  kill: "终止",
  update: "更新",
  pause: "暂停",
  unpause: "继续",
};
let generation = 0,
  timer: ReturnType<typeof setTimeout>,
  cancelled = false;
function stop() {
  ++generation;
  clearTimeout(timer);
  busy.value = false;
}
async function poll(n: number) {
  busy.value = true;
  try {
    const data = await request<string[][]>(props.assetId, "eventWindow");
    if (n !== generation) return;
    error.value = "";
    events.value = [
      ...new Map(
        [...data, ...events.value].map((r) => [JSON.stringify(r), r]),
      ).values(),
    ]
      .sort((a, b) => b[0].localeCompare(a[0]))
      .slice(0, 500);
  } catch (e) {
    if (n === generation) error.value = scrub(String(e));
  } finally {
    if (n === generation) {
      busy.value = false;
      timer = setTimeout(() => poll(n), error.value ? 10000 : 2500);
    }
  }
}
watch(
  () => [props.visible, mode.value, paused.value],
  () => {
    stop();
    if (props.visible && mode.value === "events" && !paused.value)
      void poll(generation);
  },
  { immediate: true },
);
onBeforeUnmount(() => {
  stop();
  cancelled = true;
});
type Check = { local: string; remote: string; changed: boolean };
const reports = ref<Record<string, Check | string>>({});
async function check(items: Container[]) {
  if (
    checking.value ||
    !(await preview(
      "查询远程镜像清单",
      props.target +
        "\n将通过引擎所在主机的 Docker CLI 访问镜像仓库。未指定仓库的名称将发送至 Docker Hub。仅检查版本，不拉取镜像。\n" +
        items.map((c) => c.name + " · " + (c.reference || c.image)).join("\n"),
    ))
  )
    return;
  checking.value = true;
  try {
    for (const c of items) {
      if (cancelled || !props.visible || mode.value !== "updates") break;
      reports.value[c.id] = "检查中…";
      try {
        reports.value[c.id] = await request<Check>(
          props.assetId,
          "checkImage",
          c.id,
          { image: c.reference || c.image },
        );
      } catch (e) {
        reports.value[c.id] = scrub(String(e));
      }
    }
  } finally {
    checking.value = false;
  }
}
function status(r?: Check | string) {
  return typeof r === "string"
    ? r
    : r
      ? r.changed
        ? "有新版本"
        : "已是当前版本"
      : "尚未检查";
}
function detail(r?: Check | string) {
  return r && typeof r !== "string" ? r.local + " → " + r.remote : "";
}
</script>
<template>
  <section class="watch-panel">
    <div class="op-line">
      <button :class="{ primary: mode === 'events' }" @click="mode = 'events'">
        实时事件</button
      ><button
        :class="{ primary: mode === 'updates' }"
        @click="mode = 'updates'"
      >
        镜像更新检查
      </button>
      <span class="spacer" />
      <template v-if="mode === 'events'"
        ><AInput v-model:value="filter" placeholder="筛选容器或事件" /><button
          @click="paused = !paused"
        >
          {{ paused ? "继续" : "暂停" }}
        </button></template
      >
      <button
        v-else
        :disabled="checking || !containers.length"
        @click="check(containers)"
      >
        检查全部
      </button>
    </div>
    <template v-if="mode === 'events'">
      <p>
        {{
          error ||
          (paused
            ? "已暂停"
            : busy
              ? "同步事件中…"
              : "每 2.5 秒获取最近 5 分钟的容器事件，当前页最多保留 500 条。")
        }}
      </p>
      <p v-if="!visibleEvents.length && !busy && !error">暂无匹配事件</p>
      <div
        class="event"
        v-for="[at, id, action, name] in visibleEvents"
        :key="at + id + action"
      >
        <time>{{
          new Date(Number(at) / 1e6).toLocaleTimeString()
        }}</time><strong>{{ states[action] || action }}</strong
        ><span>{{ scrub(name) }}</span
        ><code>{{ id.slice(0, 12) }}</code>
      </div>
    </template>
    <template v-else>
      <p v-if="!containers.length">请先在上方加载容器。</p>
      <p v-else>
        对比运行版本与远程标签对应平台的镜像配置摘要。将鼠标移至状态可查看摘要。
      </p>
      <div class="event" v-for="c in containers" :key="c.id">
        <b>{{ scrub(c.name) }}</b><span>{{
          scrub(c.reference || c.image)
        }}</span
        ><span :title="detail(reports[c.id])">{{ status(reports[c.id]) }}</span
        ><button :disabled="checking" @click="check([c])">检查</button>
      </div>
    </template>
  </section>
</template>
<style scoped>
.watch-panel {
  padding: var(--lg);
  overflow: auto;
  min-height: 0;
  flex: 1;
}
.event {
  display: grid;
  align-items: center;
  grid-template-columns: 1fr 1.5fr 2fr auto;
  gap: var(--pad);
  padding: var(--pad);
  border-bottom: 1px solid var(--grid);
  overflow-wrap: anywhere;
}
.op-line {
  margin-bottom: var(--lg);
}
.ant-input {
  max-width: var(--op-input);
}
time,
p,
code {
  color: var(--secondary);
}
strong {
  color: var(--accent);
}
</style>
