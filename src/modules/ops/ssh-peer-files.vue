<script setup lang="ts">
import { computed, ref, onBeforeUnmount, watch, nextTick } from "vue";
import { Modal as AModal, Modal, Input as AInput } from "ant-design-vue";
import { editor } from "monaco-editor/esm/vs/editor/editor.api.js";
import { useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { api } from "../../api/client";
import { mask, safeDraft } from "../../api/privacy";
const props = defineProps<{
  session: string;
  distribute: boolean;
  local: string;
  remote: string;
  root?: string;
  name?: string;
}>();
const hub = useOps(),
  ws = useWorkspace();
const origin = computed(() =>
  hub.state.assets.find(
    (a) =>
      a.id === hub.shells.find((s) => s.session === props.session)?.assetId,
  ),
);
const hosts = computed(() => {
  const seen = new Set<string>();
  return hub.shells.flatMap((s) => {
    const a = hub.state.assets.find((v) => v.id === s.assetId);
    if (
      !origin.value ||
      !a ||
      a.env !== origin.value.env ||
      a.project !== origin.value.project ||
      seen.has(a.id) ||
      (!props.distribute && origin.value.id === a.id)
    )
      return [];
    seen.add(a.id);
    return [{ id: s.session, label: mask(a.name + " · " + hub.describe(a)) }];
  });
});
const open = ref(false),
  busy = ref(false),
  error = ref(""),
  path = ref(""),
  left = ref(""),
  selected = ref<string[]>([]),
  area = ref<HTMLElement>();
let view: editor.IStandaloneDiffEditor | undefined,
  models: editor.ITextModel[] = [],
  revision = 0;
type Row = {
  id: string;
  label: string;
  state: string;
  source: string;
  version: string;
  result?: string;
};
const rows = ref<Row[]>([]);
const ready = computed(() =>
  rows.value.filter((r) => ["新增", "覆盖"].includes(r.state) && !r.result),
);
function reset() {
  revision++;
  view?.dispose();
  view = undefined;
  models.forEach((m) => m.dispose());
  models = [];
  error.value = "";
  rows.value = [];
}
watch(
  [
    open,
    path,
    left,
    selected,
    () => props.name,
    () => props.local,
    () => props.root,
    () => props.session,
  ],
  reset,
  { deep: true },
);
onBeforeUnmount(reset);
function show() {
  const dir = props.remote.replace(/\/$/, "") + "/";
  left.value = dir + (props.name || "");
  path.value = props.distribute ? props.remote : left.value;
  selected.value = props.distribute ? [] : [hosts.value[0]?.id || ""];
  open.value = true;
}
async function read(session: string, file: string) {
  const i = file.lastIndexOf("/");
  if (!file.startsWith("/") || !file.slice(i + 1))
    throw Error("请输入文件绝对路径");
  const { text, version } = await api<{ text: string; version: string }>(
    "ssh_files",
    {
      session,
      request: {
        action: "read",
        remote: file.slice(0, i) || "/",
        name: file.slice(i + 1),
      },
    },
  );
  const masked = text
    .replace(
      /-----BEGIN [^-]*PRIVATE KEY-----[\s\S]*?(?:-----END [^-]*PRIVATE KEY-----|$)/g,
      "******",
    )
    .split("\n")
    .map((s) => (safeDraft(s) ? s : "******"))
    .join("\n");
  return { masked, version };
}
function send(id: string, r?: Row) {
  return api<{
    source: string;
    version: string;
    state: string;
    backup?: string;
  }>("ssh_files", {
    session: id,
    request: {
      action: r ? "distributeFile" : "distributePreview",
      peer: props.session,
      mode: props.root,
      local: props.local,
      remote: path.value,
      name: props.name,
      text: r?.source,
      version: r?.version,
    },
  });
}
async function preview() {
  reset();
  const token = revision;
  busy.value = true;
  try {
    if (!props.distribute) {
      const [a, b] = await Promise.all([
        read(props.session, left.value),
        read(selected.value[0], path.value),
      ]);
      await nextTick();
      if (revision !== token || !area.value) return;
      error.value =
        a.version === b.version ? "内容相同" : "内容不同，敏感行已隐藏";
      view = editor.createDiffEditor(area.value, {
        automaticLayout: true,
        readOnly: true,
        originalEditable: false,
        theme: ws.dark ? "vs-dark" : "vs",
        minimap: { enabled: false },
        ignoreTrimWhitespace: false,
      });
      models = [a, b].map((x) => editor.createModel(x.masked));
      view.setModel({ original: models[0], modified: models[1] });
      return;
    }
    let digest = "";
    for (const { id, label } of hosts.value.filter((h) =>
      selected.value.includes(h.id),
    )) {
      if (token !== revision) break;
      try {
        const item = await send(id);
        if (digest && digest !== item.source) {
          rows.value = [];
          error.value = "分发源已变化，请重新预览";
          return;
        }
        digest = item.source;
        if (token === revision) rows.value.push({ id, label, ...item });
      } catch (e) {
        if (token === revision)
          rows.value.push({
            id,
            label,
            state: mask(String(e)),
            source: "",
            version: "",
          });
      }
    }
  } catch (e) {
    if (token === revision) error.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
function apply() {
  const token = revision,
    targets = ready.value;
  Modal.confirm({
    title: "确认分发 " + mask(props.name || ""),
    content:
      mask(path.value) +
      " · " +
      targets.map((t) => t.label + " " + t.state).join("、") +
      "。覆盖前备份，逐台确认。",
    okText: "继续",
    cancelText: "取消",
    async onOk() {
      if (token !== revision || busy.value) return;
      busy.value = true;
      try {
        for (const r of targets) {
          if (token !== revision) break;
          try {
            const data = await send(r.id, r);
            r.result = data?.backup ? "备份至 " + mask(data.backup) : "已校验";
          } catch (e) {
            r.result = mask(String(e));
          }
        }
      } finally {
        busy.value = false;
      }
    },
  });
}
</script>
<template>
  <button
    @click="show"
    :disabled="distribute && (!name || !root)"
    :title="
      distribute ? '勾选一个本机普通文件' : '对比两个已连接服务器上的文本文件'
    "
  >
    {{ distribute ? "多机分发" : "跨机对比" }}
  </button>
  <AModal
    v-model:open="open"
    :title="
      (distribute ? '多机分发' : '跨机对比') +
      ' · ' +
      hub.projectName(origin?.project || '') +
      ' / ' +
      origin?.env
    "
    :closable="!busy"
    :mask-closable="!busy"
    :keyboard="!busy"
    :footer="null"
    width="min(94vw,var(--object-drawer))"
    destroy-on-close
  >
    <section class="peer">
      <p v-if="!hosts.length">请先连接同项目、同环境的目标服务器。</p>
      <template v-if="distribute">
        <p>
          本机 {{ mask(local + "/" + name) }} · 单文件最多 128
          MiB，覆盖前在同目录备份并校验
        </p>
        <label v-for="h in hosts" :key="h.id"
          ><input
            v-model="selected"
            type="checkbox"
            :value="h.id"
            :disabled="busy"
          />{{ h.label }}</label
        >
        <AInput
          v-model:value="path"
          placeholder="目标绝对目录"
          :disabled="busy"
        />
      </template>
      <template v-else>
        <div class="op-line">
          <b>{{ mask(origin?.name || "") }}</b><AInput
            v-model:value="left"
            placeholder="左侧文件绝对路径"
            :disabled="busy"
          />
        </div>
        <div class="op-line">
          <select
            v-model="selected[0]"
            :disabled="busy"
            aria-label="右侧服务器"
          >
            <option v-for="h in hosts" :key="h.id" :value="h.id">
              {{ h.label }}
            </option></select
          ><AInput
            v-model:value="path"
            placeholder="右侧文件绝对路径"
            :disabled="busy"
          />
        </div>
      </template>
      <div class="op-line">
        <button
          class="primary"
          @click="preview"
          :disabled="busy || !selected[0] || !path"
        >
          {{ busy ? "处理中…" : distribute ? "预览分发" : "开始对比" }}
        </button>
        <button v-if="ready.length" :disabled="busy" @click="apply">
          分发至 {{ ready.length }} 台</button
        >{{ error }}
      </div>
      <p v-for="r in rows" :key="r.id">
        {{ r.label }} · {{ r.state }} {{ r.result }}
      </p>
      <div v-if="!distribute" ref="area" class="diff-view" /></section
  ></AModal>
</template>
<style scoped>
.peer {
  display: grid;
  gap: var(--pad);
  min-width: 0;
  grid-template-columns: minmax(0, 1fr);
}
.peer b,
.peer select {
  min-width: var(--op-field);
  max-width: var(--op-input);
}
.peer label {
  display: flex;
  align-items: center;
  gap: var(--gap);
}
.diff-view {
  height: 50vh;
  overflow: hidden;
}
</style>
