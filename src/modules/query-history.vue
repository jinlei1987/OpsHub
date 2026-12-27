<script setup lang="ts">
import { computed, ref, watch, nextTick } from "vue";
import { Star, ArrowUpRight } from "lucide-vue-next";
import QueryFavorites from "./query-favorites.vue";
import { useWorkspace } from "../stores/workspace";
import { useOps } from "../stores/ops";
import { desktop } from "../api/client";
import { unlocked } from "../api/project-access";
defineProps<{ remember: boolean }>();
const emit = defineEmits<{ close: [] }>();
const ws = useWorkspace(),
  hub = useOps(),
  favorites = ref<InstanceType<typeof QueryFavorites>>();
const term = ref(""),
  status = ref(""),
  connection = ref(""),
  date = ref(""),
  limit = ref(30);
const ready = computed(() => !desktop || unlocked.has(hub.project));
const localDay = (at?: number) =>
  at ? new Date(at).toLocaleDateString("sv-SE") : "";
const entries = computed(() =>
  ws.history.filter(
    (h) =>
      h.project === hub.project &&
      hub.owner(h.id) === hub.project &&
      ws.resolve(h.id),
  ),
);
const targets = computed(() => [...new Set(entries.value.map((h) => h.id))]);
const matches = computed(() =>
  entries.value.filter(
    (h) =>
      (!connection.value || h.id === connection.value) &&
      (!date.value || localDay(h.at) === date.value) &&
      (!status.value || h.ok === (status.value === "ok")) &&
      [h.text, ws.connectionName(h.id), h.time]
        .join(" ")
        .toLowerCase()
        .includes(term.value.trim().toLowerCase()),
  ),
);
watch([term, status, connection, date], () => (limit.value = 30));
function reset() {
  term.value = status.value = connection.value = date.value = "";
}
watch([() => hub.project, ready], reset);
async function save(row: (typeof ws.history)[number]) {
  favorites.value?.fromHistory(row);
  await nextTick();
  favorites.value?.$el.querySelector('input[placeholder="收藏名称"]')?.focus();
}
</script>
<template>
  <QueryFavorites ref="favorites" :remember="remember" @close="emit('close')" />
  <p class="muted">
    当前项目 · {{ matches.length }} 条匹配 · 最多 500
    条，点击仅打开，不自动执行。
  </p>
  <div class="history-tools">
    <input type="search" v-model="term" placeholder="查找 SQL、连接或时间" />
    <select v-model="status" aria-label="执行结果">
      <option value="">全部</option>
      <option value="ok">成功</option>
      <option value="error">失败</option>
    </select>
  </div>
  <div class="history-tools">
    <select aria-label="历史连接" v-model="connection">
      <option value="">全部连接</option>
      <option v-for="id in targets" :key="id" :value="id">
        {{ ws.connectionName(id) }}
      </option>
    </select>
    <input type="date" aria-label="执行日期" v-model="date" />
    <button @click="reset">重置</button>
  </div>
  <p v-if="!matches.length">暂无匹配的历史记录</p>
  <div v-for="(h, i) in matches.slice(0, limit)" :key="i" class="entry">
    <button
      class="history"
      @click="
        ws.create(h.id, undefined, h.text);
        emit('close');
      "
    >
      <span :class="h.ok ? 'success' : 'failure'"
        >{{ ws.connectionName(h.id) }} · {{ localDay(h.at) || "旧记录" }}
        {{ h.time }} · {{ h.ms }} ms <ArrowUpRight
      /></span>
      <code>{{ h.text }}</code>
    </button>
    <button title="收藏这条历史" :disabled="!ready" @click="save(h)">
      <Star />
    </button>
  </div>
  <button v-if="matches.length > limit" @click="limit += 30">更多记录</button>
</template>
<style scoped>
.entry {
  display: flex;
  align-items: center;
  gap: var(--gap);
}
.history,
.history-tools > * {
  min-width: 0;
}
.history-tools select[aria-label="历史连接"] {
  flex: 1;
}
.history code {
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 4;
  overflow: hidden;
}
</style>
