<script lang="ts">
export interface RemoteDocument {
  cache?: { draft: string; project: string };
  compare?: boolean;
  owner?: string;
  draft?: string;
  line?: number;
  session: string;
  target: string;
  remote: string;
  name: string;
  version: string;
  text: string;
}
</script>
<script setup lang="ts">
import { computed, ref, onMounted, onBeforeUnmount } from "vue";
import {
  Modal,
  Modal as AModal,
  Button as AButton,
  message,
} from "ant-design-vue";
import {
  Search,
  Replace,
  WrapText,
  Columns2,
  Undo2,
  Redo2,
  FileCode2,
} from "lucide-vue-next";
import * as monaco from "monaco-editor/esm/vs/editor/editor.api.js";
import "monaco-editor/esm/vs/editor/contrib/find/browser/findController.js";
import "monaco-editor/esm/vs/basic-languages/shell/shell.contribution";
import "monaco-editor/esm/vs/basic-languages/ini/ini.contribution";
import "monaco-editor/esm/vs/basic-languages/yaml/yaml.contribution";
import "monaco-editor/esm/vs/basic-languages/python/python.contribution";
import "monaco-editor/esm/vs/basic-languages/javascript/javascript.contribution";
import "monaco-editor/esm/vs/basic-languages/dockerfile/dockerfile.contribution";
import "monaco-editor/esm/vs/basic-languages/xml/xml.contribution";
import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import { api, shortcut } from "../../api/client";
import { mask } from "../../api/privacy";
import { sizeLabel } from "../../stores/ssh-transfers";
import { useMonitoring } from "../../stores/monitoring";
import { useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";

const props = defineProps<{
  doc: RemoteDocument;
  tabs: RemoteDocument[];
  connected: boolean;
}>();
const emit = defineEmits<{
  close: [];
  saved: [];
  hide: [];
  switch: [RemoteDocument];
}>();
const file = props.doc;
const path = mask(
  file.target + " · " + file.remote.replace(/\/$/, "") + "/" + file.name,
);
const types: Record<string, string> = {
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  json: "javascript",
  js: "javascript",
  env: "ini",
  ini: "ini",
  properties: "ini",
  conf: "ini",
  yaml: "yaml",
  yml: "yaml",
  py: "python",
  xml: "xml",
  sql: "sql",
  dockerfile: "dockerfile",
};
const ext = file.name.toLowerCase().split(".").pop()!;
const lang = Object.hasOwn(types, ext) ? types[ext] : "plaintext";
const ws = useWorkspace(),
  hub = useOps(),
  monitor = useMonitoring();
const host = ref<HTMLDivElement>(),
  dirty = ref(false),
  wrap = ref(false),
  diff = ref(!!file.compare),
  saving = ref(false),
  failed = ref(""),
  cursor = ref({ lineNumber: 1, column: 1 });
const size = sizeLabel(new TextEncoder().encode(file.text).length);
const mixed =
  (/\r\n/.test(file.text) && /(^|[^\r])\n/.test(file.text)) ||
  /\r(?!\n)/.test(file.text);
const eol = file.text.includes("\r\n") ? "CRLF" : "LF";
const disabled = computed(
  () => !dirty.value || saving.value || reading.value || !props.connected,
);
let model: monaco.editor.ITextModel,
  original: monaco.editor.ITextModel | undefined;
let instance:
  | monaco.editor.IStandaloneCodeEditor
  | monaco.editor.IStandaloneDiffEditor
  | undefined;
let editor: monaco.editor.IStandaloneCodeEditor;
const jumpLine = ref(1);
function jump() {
  const line = Math.min(
    model.getLineCount(),
    Math.max(1, Math.trunc(jumpLine.value) || 1),
  );
  editor.setPosition({ lineNumber: line, column: 1 });
  editor.revealLineInCenter(line);
  editor.focus();
}
async function compareRemote() {
  const session = file.session;
  reading.value = true;
  try {
    const latest = await api<{ text: string; version: string }>("ssh_files", {
      session,
      request: { action: "read", remote: file.remote, name: file.name },
    });
    if (!props.connected || session !== file.session || model.isDisposed())
      return;
    if (latest.version === file.version) {
      message.info("远端版本未变化");
      return;
    }
    original?.setValue(latest.text);
    file.text = latest.text;
    file.version = latest.version;
    diff.value = true;
    restoring.value = "";
    syncDraft();
    mountEditor();
    failed.value = "左侧为最新远端内容，右侧为草稿。请手动合并后重新确认保存。";
  } catch (e) {
    failed.value = mask(String(e));
  } finally {
    reading.value = false;
  }
}
let flushTimer: number | undefined;
let queue = Promise.resolve();
function flush(clear = false) {
  window.clearTimeout(flushTimer);
  flushTimer = undefined;
  if (!file.cache) return;
  const content =
    clear || file.draft === undefined
      ? ""
      : JSON.stringify({ text: file.draft, version: file.version });
  queue = queue
    .then(async () => {
      await api("workspace_snapshot", { ...file.cache, content });
    })
    .catch(() => {
      message.warning("本机加密草稿保存失败，请保留当前标签");
    });
}
function syncDraft() {
  const v = model.getValue(monaco.editor.EndOfLinePreference.TextDefined, true);
  dirty.value = v !== file.text;
  file.draft = dirty.value ? v : undefined;
  window.clearTimeout(flushTimer);
  flushTimer = window.setTimeout(() => flush(), 350);
  if (!dirty.value) restoring.value = "";
}
function mountEditor() {
  if (!host.value) return;
  const pos = editor?.getPosition();
  instance?.dispose();
  const options: monaco.editor.IStandaloneEditorConstructionOptions = {
    automaticLayout: true,
    model: null,
    theme: ws.dark ? "vs-dark" : "hub",
    fontFamily: getComputedStyle(document.documentElement).getPropertyValue(
      "--mono",
    ),
    fontSize: 14,
    minimap: { enabled: false },
    lineNumbersMinChars: 3,
    scrollBeyondLastLine: false,
    wordWrap: wrap.value ? "on" : "off",
    readOnly: saving.value,
    ariaLabel: "远端文件内容",
    links: false,
    wordBasedSuggestions: "off",
    quickSuggestions: false,
  };
  if (diff.value) {
    original ??= monaco.editor.createModel(file.text, lang);
    const comparison = monaco.editor.createDiffEditor(host.value!, {
      ...options,
      renderSideBySide: true,
      originalEditable: false,
      ignoreTrimWhitespace: false,
    });
    comparison.setModel({ original, modified: model });
    instance = comparison;
    editor = comparison.getModifiedEditor();
  } else {
    editor = monaco.editor.create(host.value!, { ...options, model });
    instance = editor;
  }
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, save);
  editor.onDidChangeCursorPosition((e) => (cursor.value = e.position));
  if (pos) {
    editor.setPosition(pos);
    editor.revealPositionInCenterIfOutsideViewport(pos);
  }
  editor.focus();
}
onMounted(() => {
  const env = self as typeof self & { MonacoEnvironment: monaco.Environment };
  env.MonacoEnvironment ??= { getWorker: () => new EditorWorker() };
  model = monaco.editor.createModel(file.draft ?? file.text, lang);
  dirty.value = file.draft !== undefined;
  model.onDidChangeContent(syncDraft);
  mountEditor();
  if (file.line) {
    editor.setPosition({ lineNumber: file.line, column: 1 });
    editor.revealLineInCenter(file.line);
  }
});
onBeforeUnmount(() => {
  if (flushTimer !== undefined) flush();
  instance?.dispose();
  model?.dispose();
  original?.dispose();
});
function action(id: string) {
  editor.focus();
  editor.trigger("toolbar", id, null);
}
function leave() {
  if (saving.value) return;
  if (!dirty.value) {
    flush(true);
    return emit("close");
  }
  Modal.confirm({
    title: "放弃未保存的修改？",
    content: path,
    okText: "放弃修改",
    cancelText: "继续编辑",
    onOk: () => {
      flush(true);
      emit("close");
    },
  });
}
type Backup = { name: string; modified?: number; size: number };
const backups = ref<Backup[]>([]),
  viewing = ref(false),
  reading = ref(false),
  restoring = ref("");
async function versions() {
  reading.value = true;
  try {
    const result = await api<{ rows: Backup[]; path: string }>("ssh_files", {
      session: file.session,
      request: { action: "list", remote: file.remote },
    });
    if (result.path !== file.remote) throw Error("原目录已变化");
    const prefix = file.name + ".opshub-";
    backups.value = result.rows
      .filter(
        (v) =>
          v.name.startsWith(prefix) &&
          /^[0-9a-f-]{36}\.bak$/i.test(v.name.slice(prefix.length)),
      )
      .sort((a, b) => (b.modified || 0) - (a.modified || 0));
    viewing.value = true;
  } catch (e) {
    message.error(mask(String(e)));
  } finally {
    reading.value = false;
  }
}
async function examine(b: Backup) {
  reading.value = true;
  try {
    const r = await api<{ text: string }>("ssh_files", {
      session: file.session,
      request: { action: "read", name: b.name, remote: file.remote },
    });
    if (dirty.value || !props.connected) return;
    if (r.text === file.text) return message.info("该版本与当前内容相同");
    restoring.value = b.name;
    viewing.value = false;
    model.pushEditOperations(
      [],
      [{ range: model.getFullModelRange(), text: r.text }],
      () => null,
    );
    diff.value = true;
    mountEditor();
  } catch (e) {
    message.error(mask(String(e)));
  } finally {
    reading.value = false;
  }
}
function save() {
  if (disabled.value) return;
  const text = model.getValue(
    monaco.editor.EndOfLinePreference.TextDefined,
    true,
  );
  if (new TextEncoder().encode(text).length > 8 * 1024 * 1024) {
    message.error("编辑后超过 8 MiB，未保存");
    return;
  }
  if (file.text === text) {
    message.info("文件内容没有变化");
    return;
  }
  const savedSession = file.session;
  saving.value = true;
  editor.updateOptions({ readOnly: true });
  function unlock() {
    saving.value = false;
    editor.updateOptions({ readOnly: false });
  }
  Modal.confirm({
    title: restoring.value ? "确认恢复远端历史版本？" : "确认保存远端文件？",
    content:
      path +
      "。保存前核对版本并在原目录生成 .bak 备份。" +
      (mixed
        ? "文件换行符将统一为 " +
          model.getEOL().replace("\r", "CR").replace("\n", "LF") +
          "。"
        : ""),
    okText: "备份并保存",
    cancelText: "继续编辑",
    onCancel: unlock,
    async onOk() {
      try {
        if (!props.connected || file.session !== savedSession)
          throw Error("会话已变化，请重新核对");
        const result = await api<{ backup: string }>("ssh_files", {
          session: file.session,
          request: {
            action: restoring.value ? "restoreVersion" : "save",
            name: file.name,
            remote: file.remote,
            version: file.version,
            text,
          },
        });
        const assetId = hub.shells.find(
          (s) => s.session === savedSession,
        )?.assetId;
        const machine = hub.assets.find((a) => a.id === assetId);
        if (machine)
          monitor.notice(
            machine.project,
            machine,
            restoring.value ? "已恢复文件历史版本" : "已备份并保存文件",
          );
        message.success("已保存，备份路径 " + mask(result.backup), 6);
        flush(true);
        emit("saved");
      } catch (e) {
        failed.value = mask(String(e));
        unlock();
        if (failed.value.includes("远端内容已变化") && props.connected)
          await compareRemote();
      }
    },
  });
}
</script>
<template>
  <a-modal
    open
    width="86vw"
    :mask-closable="false"
    :keyboard="false"
    :closable="!saving"
    @cancel="leave"
    :style="{ top: '5vh' }"
  >
    <template #title
      ><div class="op-line">
        <FileCode2 />在线编辑 · {{ mask(file.name)
        }}<small v-if="dirty" class="dirty">未保存</small>
      </div></template
    >
    <div class="op-line editor-tabs">
      <button
        v-for="d in tabs"
        :key="d.remote + '/' + d.name"
        :title="mask(d.remote)"
        :disabled="saving || reading"
        :class="{ on: d === file }"
        @click="emit('switch', d)"
      >
        {{ mask(d.name) }}{{ d.draft !== undefined ? " •" : "" }}
      </button>
      <button :disabled="saving || reading" @click="emit('hide')">
        ＋ 打开其他文件
      </button>
    </div>
    <div class="file-editor">
      <div class="op-line bar">
        <span class="op-grow" :title="path">{{ path }}</span>
        <a-button
          type="text"
          :disabled="!connected || saving || dirty"
          :loading="reading"
          @click="versions"
          >历史版本</a-button
        >
        <a-modal
          v-model:open="viewing"
          :footer="null"
          title="历史版本 · 选择备份查看差异"
        >
          <p>选中后载入草稿，确认保存后才会恢复。当前版本将另行备份。</p>
          <p v-if="!backups.length">同目录暂无此文件的 OpsHub 备份</p>
          <a-button
            v-for="b in backups"
            :key="b.name"
            type="text"
            :title="mask(b.name)"
            :disabled="reading"
            @click="examine(b)"
            >{{
              b.modified
                ? new Date(b.modified * 1000).toLocaleString()
                : "未知时间"
            }}
            · {{ sizeLabel(b.size) }} · {{ b.name.slice(-12) }}</a-button
          >
        </a-modal>
        <input
          type="number"
          aria-label="行号"
          min="1"
          v-model.number="jumpLine"
          class="line-no"
          @keydown.enter="jump"
        /><button @click="jump">跳行</button>
        <a-button type="text" title="撤销" @click="action('undo')"
          ><Undo2
        /></a-button>
        <a-button type="text" title="重做" @click="action('redo')"
          ><Redo2
        /></a-button>
        <a-button type="text" title="查找" @click="action('actions.find')"
          ><Search
        /></a-button>
        <a-button
          type="text"
          title="替换"
          @click="action('editor.action.startFindReplaceAction')"
          ><Replace
        /></a-button>
        <a-button
          type="text"
          title="自动换行"
          :class="{ on: wrap }"
          @click="
            wrap = !wrap;
            editor.updateOptions({ wordWrap: wrap ? 'on' : 'off' });
          "
          ><WrapText
        /></a-button>
        <a-button
          type="text"
          :class="{ on: diff }"
          @click="
            diff = !diff;
            mountEditor();
          "
          ><Columns2 />{{ diff ? "返回编辑" : "对比修改" }}</a-button
        >
      </div>
      <div ref="host" class="code" />
      <div class="op-line status">
        <span
          >{{
            ext === "json" ? "JSON" : lang === "plaintext" ? "纯文本" : lang
          }}
          · UTF-8 · {{ mixed ? "混合换行" : eol }} · 原文件 {{ size }}</span
        ><span class="spacer" /><span
          >行 {{ cursor.lineNumber }}，列 {{ cursor.column }}</span
        >
      </div>
      <div role="alert" v-if="!connected || failed" class="failed">
        {{
          !connected
            ? "原会话已断开，草稿暂存在此终端标签内。重连原主机后可继续。"
            : failed
        }}
      </div>
    </div>
    <template #footer
      ><a-button :disabled="saving || reading" @click="emit('hide')"
        >保留标签</a-button
      >
      <a-button
        :disabled="!connected || reading || saving"
        @click="compareRemote"
        >对比远端最新版</a-button
      ><a-button @click="leave" :disabled="saving">取消</a-button
      ><a-button
        type="primary"
        :disabled="disabled"
        :loading="saving"
        @click="save"
        >保存 {{ shortcut("⌘ S") }}</a-button
      ></template
    >
  </a-modal>
</template>
<style scoped>
.editor-tabs {
  overflow: auto;
  white-space: nowrap;
}
.line-no {
  width: 6em;
  background: var(--panel);
  color: inherit;
  border: 1px solid var(--line);
}

.file-editor {
  height: 61vh;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  overflow: hidden;
}
.code {
  flex: 1;
  min-height: 0;
  overflow: hidden;
}
.bar,
.status {
  padding: var(--sm) var(--pad);
  background: var(--wash);
  color: var(--secondary);
  font-size: var(--small);
}
.bar > span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.bar button {
  padding-inline: var(--gap);
}
.on {
  background: var(--tint);
  color: var(--accent);
}
.dirty {
  color: var(--amber);
  font-size: var(--small);
}
.failed {
  color: var(--red);
  padding: var(--gap);
  overflow-wrap: anywhere;
}
</style>
