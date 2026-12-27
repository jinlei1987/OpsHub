<script setup lang="ts">
import { ref, computed, watch } from "vue";
import {
  message,
  Input as AInput,
  Checkbox as ACheckbox,
} from "ant-design-vue";
import { useWorkspace } from "../stores/workspace";
import { useOps } from "../stores/ops";
import { safeDraft } from "../stores/workspace-snapshot";
import { desktop } from "../api/client";
import { unlocked } from "../api/project-access";
defineProps<{ remember: boolean }>();
const emit = defineEmits<{ close: [] }>();
const hub = useOps(),
  ws = useWorkspace(),
  folder = ref(""),
  name = ref(""),
  adding = ref(false),
  query = ref("");
const ready = computed(() => !desktop || unlocked.has(hub.project));
watch(
  () => [hub.project, ws.active, ready.value],
  () => {
    adding.value = false;
    source.value = undefined;
    name.value = folder.value = query.value = "";
  },
);
const groups = computed(() => {
  const out = new Map<string, typeof ws.favorites>();
  for (const item of ws.favorites) {
    if (
      hub.owner(item.id) !== hub.project ||
      ![item.folder, item.name, item.text]
        .join(" ")
        .toLowerCase()
        .includes(query.value.toLowerCase())
    )
      continue;
    if (!out.has(item.folder)) out.set(item.folder, []);
    out.get(item.folder)!.push(item);
  }
  return [...out];
});
const source = ref<{ id: string; text: string }>();
function fromHistory(row: { id: string; text: string }) {
  source.value = row;
  name.value = "";
  folder.value = "";
  adding.value = true;
}
defineExpose({ fromHistory });
function add() {
  const t = source.value ?? (ws.tab?.view === "query" ? ws.tab : undefined),
    n = name.value.trim(),
    f = folder.value.trim() || "常用";
  if (
    !ready.value ||
    !t ||
    !t.text.trim() ||
    hub.owner(t.id) !== hub.project ||
    !n
  )
    return message.warning("请选择当前项目的查询并填写名称");
  if (![n, f, t.text].every(safeDraft))
    return message.error("含疑似敏感信息，无法收藏");
  if (ws.favorites.some((r) => r.id === t.id && r.name === n && r.folder === f))
    return message.warning("该连接在文件夹中已有同名收藏");
  ws.favorites.push({ name: n, folder: f, id: t.id, text: t.text });
  adding.value = false;
  source.value = undefined;
}
</script>
<template>
  <section class="favorites">
    <a-checkbox
      v-if="desktop"
      :disabled="!remember || !ready"
      :checked="remember && ws.keepHistory.has(hub.project)"
      @change="
        (e) =>
          e.target.checked
            ? ws.keepHistory.add(hub.project)
            : ws.keepHistory.delete(hub.project)
      "
      >随工作区加密保存本项目历史</a-checkbox
    >
    <header>
      <b>SQL 收藏夹</b
      ><button
        :disabled="!ready || (!adding && ws.tab?.view !== 'query')"
        @click="
          source = undefined;
          adding = !adding;
          name = ws.tab?.name || '';
        "
      >
        {{ adding ? "取消" : "收藏当前查询" }}
      </button>
    </header>
    <small v-if="!remember">未启用工作区保存，收藏仅本次有效。</small>
    <template v-if="adding"
      ><span v-if="source"
        >收藏历史 · {{ ws.connectionName(source.id) }} ·
        {{ source.text.slice(0, 48) }}</span
      ><a-input
        v-model:value="name"
        placeholder="收藏名称"
        :maxlength="60"
      /><a-input
        v-model:value="folder"
        placeholder="文件夹，默认常用"
        :maxlength="40"
      /><button @click="add">保存收藏</button></template
    >
    <a-input
      v-if="groups.length || query"
      v-model:value="query"
      placeholder="搜索文件夹和收藏"
      allow-clear
    />
    <details open v-for="[group, items] in groups" :key="group">
      <summary>{{ group }} · {{ items.length }}</summary>
      <div v-for="f in items" :key="JSON.stringify([f.id, f.name])">
        <button
          @click="
            ws.create(f.id, f.name, f.text);
            emit('close');
          "
        >
          {{ f.name }} · {{ ws.connectionName(f.id) }}</button
        ><button
          title="取消收藏"
          @click="ws.favorites = ws.favorites.filter((v) => v !== f)"
        >
          移除
        </button>
      </div>
    </details>
  </section>
</template>
<style scoped>
.favorites {
  display: grid;
  gap: var(--gap);
  margin-block: var(--pad);
}
header,
details div {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: var(--gap);
}
button {
  color: var(--accent);
  text-align: left;
  overflow-wrap: anywhere;
}
button:last-child {
  flex: none;
}
summary {
  cursor: pointer;
}
</style>
