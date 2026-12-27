<script setup lang="ts">
import { computed, ref, onBeforeUnmount } from "vue";
import { Modal as AModal, Modal, message } from "ant-design-vue";
import { api } from "../../api/client";
import { copyText } from "../../api/clipboard";
import { mask, safeDraft } from "../../api/privacy";
import type { Asset } from "../../stores/ops";
const props = defineProps<{ session: string; asset: Asset }>(),
  emit = defineEmits<{ insert: [value: string] }>();
const open = ref(false),
  auto = ref(false),
  recording = ref(false),
  query = ref(""),
  history = ref<string[]>([]),
  find = ref(""),
  playing = ref(false),
  offset = ref(0);
type Frame = { at: number; text: string };
const frames = ref<Frame[]>([]),
  base = "ssh-history-v1:" + props.asset.project + ":" + props.asset.id,
  key = "terminal-output:" + base;
const builtins = [
  "pwd",
  "ls -lah",
  "df -h",
  "free -h",
  "uptime",
  "ps aux",
  "ss -lntu",
  "docker ps",
  "journalctl -n 50",
];
const hints = computed(() =>
  [...new Set([...history.value, ...builtins])]
    .filter(
      (s) =>
        !/[\x00-\x1f\x7f]/.test(s) &&
        safeDraft(s) &&
        s.toLowerCase().includes(query.value.toLowerCase()),
    )
    .slice(0, 30),
);
const crypt = (data: number[], seal: boolean, recording: boolean) =>
  api<number[]>("ssh_book", { session: props.session, data, seal, recording });
async function read<T>(k: string, rec: boolean): Promise<T[]> {
  const data = localStorage.getItem(k);
  if (!data) return [];
  return JSON.parse(
    new TextDecoder().decode(
      new Uint8Array(await crypt(JSON.parse(data), false, rec)),
    ),
  );
}
let timer: number | undefined,
  started = 0;
function stop() {
  clearTimeout(timer);
  playing.value = false;
}
function play() {
  stop();
  offset.value = 0;
  playing.value = true;
  function advance() {
    if (offset.value >= frames.value.length) {
      stop();
      return;
    }
    const i = offset.value++;
    timer = window.setTimeout(
      advance,
      Math.min(
        1500,
        Math.max(25, (frames.value[i + 1]?.at || 0) - frames.value[i].at),
      ),
    );
  }
  advance();
}
async function show() {
  open.value = true;
  try {
    history.value = await read<string>(base, false);
    if (!recording.value && !frames.value.length)
      frames.value = await read<Frame>(key, true);
  } catch {
    message.error("无法读取本机记录");
  }
}
function start() {
  Modal.confirm({
    title: "记录 " + mask(props.asset.name) + " 的可见输出？",
    content:
      "只保存最近 400 行普通文本，敏感行尽量过滤，仍可能含业务数据。请勿用于数据库或密钥操作。停止并保存后覆盖本机上一段记录。",
    okText: "开始记录",
    cancelText: "取消",
    onOk() {
      stop();
      frames.value = [];
      started = Date.now();
      recording.value = true;
      open.value = false;
    },
  });
}
async function save() {
  recording.value = false;
  try {
    const bytes = Array.from(
      new TextEncoder().encode(JSON.stringify(frames.value)),
    );
    localStorage.setItem(key, JSON.stringify(await crypt(bytes, true, true)));
    message.success("已加密保存当前片段");
  } catch {
    message.error("未能保存，请在断开前重试");
  }
}
function clear() {
  Modal.confirm({
    title: "清除本机当前主机的终端记录？",
    okText: "确认清除",
    cancelText: "取消",
    onOk() {
      stop();
      recording.value = false;
      frames.value = [];
      localStorage.removeItem(key);
    },
  });
}
function line(raw: string, wrapped: boolean) {
  if (!recording.value) return;
  const text =
    wrapped ||
    !safeDraft(raw) ||
    /(?:\b(?:select|insert|delete|update|alter|create|drop|from|where|values|show|returning|mysql|psql|redis-cli|mongosh)\b|:\/\/|[|]|bearer|ssh-|[a-z0-9+/_=-]{28,})/i.test(
      raw,
    )
      ? "[已隐藏]"
      : mask(raw.slice(0, 200));
  frames.value.push({ at: Date.now() - started, text });
  if (frames.value.length > 400) frames.value.shift();
}
function copy(s: string) {
  if (auto.value && s && safeDraft(s)) void copyText(s);
}
const shown = computed(() =>
  frames.value
    .slice(0, playing.value ? offset.value : undefined)
    .filter((f) => f.text.toLowerCase().includes(find.value.toLowerCase())),
);
defineExpose({ copy, line });
onBeforeUnmount(stop);
</script>
<template>
  <button title="命令提示与会话记录" @click.stop="show">
    {{ recording ? "● 记录中" : "助手" }}
  </button>
  <a-modal v-model:open="open" title="终端助手" :footer="null" @cancel="stop">
    <label
      ><input type="checkbox" v-model="auto" />选中后自动复制（本会话）</label
    >
    <p>命令提示 · 点击仅填入，不发送回车</p>
    <input v-model="query" placeholder="输入命令或搜索快捷命令历史" />
    <div class="options">
      <button
        v-for="s in hints"
        :key="s"
        @click="
          open = false;
          emit('insert', s);
        "
      >
        {{ mask(s) }}
      </button>
    </div>
    <div class="op-line">
      <button v-if="!recording" @click="start">记录输出</button
      ><button v-if="recording || frames.length" @click="save">
        {{ recording ? "停止并加密保存" : "保存片段" }}
      </button>
      <button
        v-if="frames.length && !recording"
        @click="playing ? stop() : play()"
      >
        {{ playing ? "停止" : "回放" }}</button><button
        v-if="frames.length"
        @click="clear"
      >
        清除记录
      </button>
    </div>
    <template v-if="frames.length"
      ><input v-model="find" placeholder="搜索已记录输出" />
      <pre>{{ shown.map((f) => f.text).join("\n") }}</pre>
    </template>
  </a-modal>
</template>
<style scoped>
.options,
pre {
  display: grid;
  max-height: 24vh;
  overflow: auto;
  margin-block: var(--gap);
  font-family: var(--mono);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.options button {
  text-align: left;
  padding: var(--gap);
}
input:not([type="checkbox"]) {
  width: 100%;
  padding: var(--gap);
  background: var(--wash);
  color: var(--ink);
  border: 1px solid var(--line);
  border-radius: var(--radius);
}
</style>
