<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { safeDraft } from "../../api/privacy";
import { api } from "../../api/client";
import { message } from "ant-design-vue";
import { Download, RefreshCw } from "lucide-vue-next";
import { Checkbox as ACheckbox } from "ant-design-vue";
const props = withDefaults(
  defineProps<{
    scope: string;
    errorsOnly?: boolean;
    logs: string;
    busy: boolean;
    paused?: boolean;
  }>(),
  { paused: undefined },
);
defineEmits<{ refresh: []; pause: [] }>();
const search = ref(""),
  follow = ref(true),
  viewer = ref<HTMLElement>();
const context = ref(!!props.errorsOnly),
  exclude = ref("");
watch(
  () => props.errorsOnly,
  (v) => (context.value = !!v),
);
type Rule = { include: string; exclude: string; context: boolean };
const rules = ref<Rule[]>([]);
const storageKey = () => "docker-log-rules-v1:" + props.scope;
const valid = (s: string) =>
  typeof s === "string" &&
  s.length <= 48 &&
  safeDraft(s) &&
  !/[a-z0-9_-]{24}|[^\p{L}\d ._:/-]/iu.test(s);
watch(
  () => props.scope,
  () => {
    search.value = exclude.value = "";
    context.value = !!props.errorsOnly;
    try {
      const saved = JSON.parse(localStorage.getItem(storageKey()) || "[]");
      rules.value = saved
        .filter(
          (r: Rule) =>
            valid(r.include) &&
            valid(r.exclude) &&
            typeof r.context === "boolean",
        )
        .slice(0, 12);
    } catch {
      rules.value = [];
    }
  },
  { immediate: true },
);
function save(index?: number) {
  const next = [...rules.value];
  if (index !== undefined) next.splice(index, 1);
  else {
    const rule = {
      include: search.value.trim(),
      exclude: exclude.value.trim(),
      context: context.value,
    };
    if (!valid(rule.include) || !valid(rule.exclude))
      return message.warning("仅保存简短、非敏感的筛选关键词");
    if (!next.some((r) => JSON.stringify(r) === JSON.stringify(rule)))
      next.unshift(rule);
  }
  try {
    localStorage.setItem(storageKey(), JSON.stringify(next.slice(0, 12)));
    rules.value = next.slice(0, 12);
  } catch {
    message.error("未保存筛选规则");
  }
}

const lines = computed(() => {
  const q = search.value.trim().toLowerCase();
  if (!props.logs) return [];
  const rows = props.logs.split("\n");
  const omit = exclude.value.trim().toLowerCase();
  const allowed = (s: string) => !omit || !s.toLowerCase().includes(omit);
  const includes = (s: string) => !q || s.toLowerCase().includes(q);
  if (!context.value) return rows.filter((s) => allowed(s) && includes(s));
  const keep = new Set<number>();
  rows.forEach((s, i) => {
    if (
      allowed(s) &&
      includes(s) &&
      /\b(error|fatal|panic|exception|failed|traceback)\b|异常|错误/i.test(s)
    )
      for (let j = i - 3; j <= i + 3; j++) keep.add(j);
  });
  return rows.filter((s, i) => allowed(s) && keep.has(i));
});
async function download() {
  try {
    if (
      await api<boolean>("export_csv", {
        content: lines.value.join("\n"),
        log: true,
      })
    )
      message.success("已保存筛选后的日志");
  } catch (e) {
    message.error(String(e));
  }
}
function pieces(line: string) {
  const term = search.value.trim();
  if (!term) return [line];
  const parts: string[] = [];
  const lower = line.toLowerCase(),
    key = term.toLowerCase();
  let from = 0,
    index = lower.indexOf(key);
  while (index !== -1) {
    parts.push(line.slice(from, index), line.slice(index, index + key.length));
    from = index + key.length;
    index = lower.indexOf(key, from);
  }
  parts.push(line.slice(from));
  return parts;
}
function level(line: string) {
  return /\b(error|fatal|panic)\b/i.test(line)
    ? "bad"
    : /\bwarn(ing)?\b/i.test(line)
      ? "warn"
      : /\binfo\b/i.test(line)
        ? "info"
        : "";
}
function scroll() {
  const el = viewer.value;
  if (el && follow.value) el.scrollTop = el.scrollHeight;
}
onMounted(scroll);
watch([lines, follow, () => props.busy], scroll, { flush: "post" });
</script>
<template>
  <div class="op-line log-tools">
    <input
      class="op-text"
      type="search"
      aria-label="搜索日志"
      placeholder="搜索日志"
      v-model="search"
    />
    <input
      class="op-text"
      aria-label="排除关键词"
      placeholder="排除关键词"
      v-model="exclude"
      type="search"
    />
    <button
      :disabled="!search.trim() && !exclude.trim() && !context"
      @click="save()"
      title="本机保存非敏感关键词"
    >
      保存规则
    </button>
    <a-checkbox v-model:checked="context">异常前后 3 行</a-checkbox>
    <small>{{ lines.length }} 行</small><span class="spacer" />
    <button v-if="paused !== undefined" @click="$emit('pause')">
      {{ paused ? "继续追踪" : "暂停追踪" }}
    </button>
    <button
      title="下载筛选后的日志"
      aria-label="下载日志"
      :disabled="!lines.length"
      @click="download"
    >
      <Download />
    </button>
    <a-checkbox v-model:checked="follow" title="刷新日志时滚动到末行"
      >自动滚动</a-checkbox
    >
    <button
      v-if="paused !== undefined"
      title="刷新日志"
      aria-label="刷新日志"
      :disabled="busy"
      @click="$emit('refresh')"
    >
      <RefreshCw />
    </button>
  </div>
  <div v-if="rules.length" class="op-line log-tools">
    <span v-for="(r, i) in rules" :key="i"
      ><button
        @click="
          search = r.include;
          exclude = r.exclude;
          context = r.context;
        "
      >
        {{ r.include || "全部" }}{{ r.exclude ? " · 排除 " + r.exclude : ""
        }}{{ r.context ? " · 异常" : "" }}</button
      ><button title="移除筛选规则" @click="save(i)">×</button></span
    >
  </div>
  <pre
    ref="viewer"
    tabindex="0"
  ><template v-if="lines.length"><span v-for="(line,i) in lines" :key="i" :class="level(line)"><template v-for="(part,j) in pieces(line)" :key="j"><mark v-if="j%2">{{part}}</mark><template v-else>{{part}}</template></template>{{i===lines.length-1?'':'\n'}}</span></template><template v-else>{{logs ? "没有匹配的日志" : "暂无日志"}}</template></pre>
</template>
<style scoped>
.log-tools {
  flex-wrap: wrap;
}
pre {
  max-height: 45vh;
  overflow: auto;
}
mark {
  background: var(--tint);
  color: var(--accent);
  font-weight: bold;
}
.bad {
  color: var(--red);
}
.warn {
  color: var(--orange, var(--accent));
  font-weight: 600;
}
.info {
  color: var(--green);
}
</style>
