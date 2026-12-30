<script setup lang="ts">
import { computed, ref, watch, nextTick } from "vue";
import {
  ScrollText,
  Settings2,
  Cable,
  CalendarClock,
  Columns2,
  Rows2,
  Grid2X2,
  SquarePlus,
  Search,
  Minus,
  Plus,
  FolderOpen,
  ArrowLeftRight,
  Activity,
  TerminalSquare,
} from "lucide-vue-next";
import { mask } from "../../api/privacy";
import { message, Modal } from "ant-design-vue";
import { api, desktop, names } from "../../api/client";
import { useOps, type Asset } from "../../stores/ops";
import HostAdmin from "./host-admin.vue";
import SshFiles from "./SshFiles.vue";
import SshFileEditor, { type RemoteDocument } from "./ssh-file-editor.vue";
import TransferCenter from "./ssh-transfer-center.vue";
import { useTransfers, activeJob } from "../../stores/ssh-transfers";
import SshLogs from "./ssh-logs.vue";
import HostServices from "./host-services.vue";
import HostProcesses from "./host-processes.vue";
import SyncInput from "./sync-input.vue";
import HostForwards from "./host-forwards.vue";
import HostCron from "./host-cron.vue";
import HostDisk from "./host-disk.vue";
import SshMonitor from "./SshMonitor.vue";
import SshCommands from "./SshCommands.vue";
import TerminalPane from "./TerminalPane.vue";
const emit = defineEmits<{ started: [] }>();
const props = defineProps<{
    asset: Asset;
    tabKey: string;
    autoConnect: boolean;
    focusId?: string;
  }>(),
  hub = useOps();
const font = ref(
  Math.min(24, Math.max(10, Number(localStorage.getItem("ssh-font")) || 14)),
);
watch(font, (n) => localStorage.setItem("ssh-font", String(n)));
const savedTab = hub.opened.find((t) => t.key === props.tabKey);
const panes = ref(
    (savedTab?.paneHosts || [props.asset.id]).map((host, i) => ({
      number: i + 1,
      session: "",
      host,
      dir: savedTab?.dirs?.[i] || "",
    })),
  ),
  active = ref(
    panes.value.find((p) => p.host === savedTab?.focusId)?.number || 1,
  ),
  layout = ref<"columns" | "rows" | "grid">(savedTab?.layout || "columns"),
  tool = ref("");
const diskRoot = ref("/");
function showDisk(path: string) {
  diskRoot.value = path;
  tool.value = "disk";
}
const directories = ref<Record<number, string>>({});
const targets = new Map<number, InstanceType<typeof TerminalPane>>();
const hosts = computed(() =>
  hub.state.assets.filter(
    (a) => a.kind === "ssh" && a.project === props.asset.project,
  ),
);
const hostsById = computed(() => new Map(hosts.value.map((h) => [h.id, h])));
const current = computed(() =>
  panes.value.find((p) => p.number === active.value)!,
);
const focused = computed(() => hostsById.value.get(current.value.host));
const visible = computed(() => hub.page === props.tabKey);
const session = computed(() => current.value.session);
const managementPins = ref<Record<number, string>>({});
function selectTool(key: string) {
  if (session.value) tool.value = tool.value === key ? "" : key;
  else if (focused.value?.plink) targets.get(active.value)?.manage(key);
}
function connected(pane: {number: number; session: string}, id: string, pin?: string, requested?: string) {
  pane.session = id;
  delete directories.value[pane.number];
  if (pin) managementPins.value[pane.number] = pin;
  if (id && requested && active.value === pane.number && visible.value) tool.value = requested;
}
const syncOptions = computed(() =>
  panes.value.flatMap((p) => {
    const a = hostsById.value.get(p.host);
    return p.session && a && a.env === focused.value?.env
      ? [
          {
            session: p.session,
            label:
              "终端 " +
              p.number +
              " · " +
              names[a.env] +
              " · " +
              mask(a.name + " / " + hub.describe(a)),
          },
        ]
      : [];
  }),
);
const queue = useTransfers();
const logs = ref<InstanceType<typeof SshLogs>>();
const files = ref<InstanceType<typeof SshFiles>>();
const document = ref<RemoteDocument>();
// 同一身份重新打开文件时才读取本机加密草稿。
const documents = ref<RemoteDocument[]>([]);
const owner = computed(() =>
  JSON.stringify([
    current.value.host,
    focused.value?.env,
    focused.value?.project,
    focused.value?.ssh?.fingerprint || managementPins.value[current.value.number],
    focused.value?.bastion?.targetId,
    focused.value?.user,
    focused.value?.host,
    focused.value?.port,
  ]),
);
const tabs = computed(() =>
  documents.value.filter((d) => d.owner === owner.value),
);
async function openDoc(d: RemoteDocument) {
  if (d.session !== session.value) return;
  const old = tabs.value.find(
    (t) => t.name === d.name && t.remote === d.remote,
  );
  if (old) {
    document.value = old;
    return;
  }
  if (desktop && focused.value) {
    const id = owner.value;
    try {
      const bytes = await crypto.subtle.digest(
        "SHA-256",
        new TextEncoder().encode(JSON.stringify([id, d.remote, d.name])),
      );
      const draft = Array.from(new Uint8Array(bytes), (v) =>
        v.toString(16).padStart(2, "0"),
      ).join("");
      const project = JSON.parse(id)[2] as string;
      const raw = await api<string | null>("workspace_snapshot", {
        draft,
        project,
      });
      if (id !== owner.value || session.value !== d.session) return;
      if (raw) {
        const old = JSON.parse(raw);
        if (typeof old.text === "string" && old.text !== d.text) {
          const recover = await new Promise<boolean | undefined>((resolve) =>
            Modal.confirm({
              title: "恢复本机加密草稿？",
              content:
                mask(d.name) +
                (old.version !== d.version
                  ? " · 远端已改变，将打开差异对比。"
                  : " · 不会自动写回。"),
              okText: "恢复草稿",
              cancelText: "保留并返回",
              onOk: () => resolve(true),
              onCancel: () => resolve(false),
            }),
          );
          if (!recover || id !== owner.value || session.value !== d.session)
            return;
          d.draft = old.text;
          d.compare = old.version !== d.version;
        }
      }
      d.cache = { project, draft };
    } catch {
      message.warning("无法打开本机草稿，本次仅保留在内存中");
    }
    if (id !== owner.value || session.value !== d.session) return;
  }
  documents.value.push({ ...d, owner: owner.value });
  document.value = documents.value.at(-1);
}
function closeDoc() {
  documents.value = documents.value.filter((d) => d !== document.value);
  document.value = undefined;
}
watch([session, owner], ([s, key]) => {
  if (document.value && document.value.owner !== key)
    document.value = undefined;
  if (s) for (const d of tabs.value) d.session = s;
});

const openedFiles = ref("");
const pending = computed(
  () =>
    queue.jobs.filter((j) => j.host === focused.value?.id && activeJob(j))
      .length,
);
watch([tool, session], ([key, id]) => {
  if (key === "files") openedFiles.value = id;
});
watch(session, (value) => {
  if (!value || tool.value === "disk") tool.value = "";
});
watch(
  () => [active.value, ...panes.value.map((p) => p.host)],
  () => {
    hub.syncPanes(
      props.tabKey,
      panes.value.map((p) => p.host),
      current.value.host,
    );
  },
);
// 从树中选中已打开的主机时，切到所在窗格，避免把输入发给之前的主机。
watch(
  () => props.focusId,
  (id) => {
    if (!id || current.value.host === id) return;
    const target = panes.value.find((p) => p.host === id);
    if (target) active.value = target.number;
  },
);
const layouts = [
  ["columns", "左右分屏", Columns2],
  ["rows", "上下分屏", Rows2],
  ["grid", "四分屏", Grid2X2],
] as const;
watch(
  () => [layout.value, ...panes.value.map((p) => p.dir)],
  () => {
    if (savedTab) {
      savedTab.layout = layout.value;
      savedTab.dirs = panes.value.map((p) => p.dir);
    }
  },
);
let nextNumber = panes.value.length;
function divide(mode: typeof layout.value) {
  layout.value = mode;
  const count = mode === "grid" ? 4 : 2;
  const host = current.value.host;
  // 新窗格先选主机再连接，切换布局不终止已有会话。
  if (panes.value.length < count) {
    const first = nextNumber + 1;
    while (panes.value.length < count)
      panes.value.push({ number: ++nextNumber, session: "", host, dir: "" });
    active.value = first;
  }
}
function remove(n: number) {
  if (panes.value.length <= 1) return;
  panes.value = panes.value.filter((p) => p.number !== n);
  if (active.value === n) active.value = panes.value[0].number;
  if (panes.value.length === 2 && layout.value === "grid")
    layout.value = "columns";
}
const initialMount = ref<{ session: string; path: string }>();
watch(
  [() => hub.fileTarget, () => panes.value.map((p) => p.session), visible],
  async ([target]) => {
    if (!target || target.key !== props.tabKey || !visible.value) return;
    const p = panes.value.find(
      (p) =>
        p.session &&
        (!target.session || target.session === p.session) &&
        hub.shells.some(
          (s) => s.session === p.session && s.assetId === target.asset,
        ),
    );
    if (!p?.session) return;
    hub.fileTarget = undefined;
    const reuse = openedFiles.value === p.session && !!files.value;
    if (!reuse) initialMount.value = { session: p.session, path: target.path };
    active.value = p.number;
    tool.value = "files";
    openedFiles.value = p.session;
    await nextTick();
    if (
      reuse &&
      session.value === p.session &&
      !files.value?.openMount(target.path)
    )
      message.warning("文件管理忙，请稍后重试");
    initialMount.value = undefined;
  },
  { flush: "post" },
);
watch(
  () => hub.commandTarget,
  (t) => {
    if (!t || !panes.value.some((p) => p.session === t.session)) return;
    active.value = panes.value.find((p) => p.session === t.session)!.number;
    tool.value = "commands";
  },
);
function openTmux() {
  const host = focused.value;
  if (!host?.ssh) return;
  Modal.confirm({
    title: "接续 tmux · " + mask(host.name),
    content:
      "新开一个标签，接入该账号的 OpsHub 持久会话。共享终端能看到彼此的输入，需在服务器安装 tmux。",
    okText: "连接",
    cancelText: "取消",
    onOk() {
      hub.openTmux(host);
    },
  });
}
const tools = [
  ["files", "文件管理", FolderOpen],
  ["transfers", "传输任务", ArrowLeftRight],
  ["logs", "实时日志", ScrollText],
  ["services", "服务与端口", Settings2],
  ["metrics", "主机监控", Activity],
  ["admin", "巡检与账号", Settings2],
  ["commands", "快捷命令", TerminalSquare],
  ["forwards", "端口转发", Cable],
  ["cron", "定时任务", CalendarClock],
] as const;
</script>
<template>
  <header class="op-line op-head ssh-head">
    <TerminalSquare /><b v-if="focused" :title="mask(hub.caption(focused))"
      >{{ names[focused.env] }} · {{ mask(hub.describe(focused)) }}</b
    >
    <span class="spacer" />
    <SyncInput
      v-if="panes.length > 1"
      :options="syncOptions"
      :visible="visible"
    />
    <button v-if="focused?.ssh" title="新标签接续 tmux" @click="openTmux">
      tmux
    </button>
    <button title="搜索终端" @click="targets.get(active)?.find()">
      <Search />
    </button>
    <button title="减小字体" :disabled="font <= 10" @click="font--">
      <Minus />
    </button>
    <small>{{ font }}</small>
    <button title="增大字体" :disabled="font >= 24" @click="font++">
      <Plus />
    </button>
    <button
      v-for="[mode, title, icon] in layouts"
      :key="mode"
      :title="title"
      :aria-label="title"
      :aria-pressed="layout === mode && panes.length > 1"
      :class="{ chosen: layout === mode && panes.length > 1 }"
      :disabled="mode !== 'grid' && panes.length > 2"
      @click="divide(mode)"
    >
      <component :is="icon" />
    </button>
    <button
      title="新建终端 Tab"
      aria-label="新建终端 Tab"
      :disabled="!focused"
      @click="focused && hub.openTerminal(focused)"
    >
      <SquarePlus />Tab
    </button>
  </header>
  <div class="panes" :class="panes.length > 1 ? layout : ''">
    <template v-for="pane in panes" :key="pane.number + ':' + pane.host">
      <TerminalPane
        v-if="hostsById.has(pane.host)"
        :ref="
          (el) =>
            el
              ? targets.set(
                  pane.number,
                  el as InstanceType<typeof TerminalPane>,
                )
              : targets.delete(pane.number)
        "
        :asset="hostsById.get(pane.host)!"
        :hosts="hosts"
        :resume-tmux="
          pane.number === 1 && savedTab?.tmux && pane.host === asset.id
        "
        :tab-key="tabKey"
        :management-tool="pane.number === 1 ? savedTab?.managementTool : undefined"
        :auto-connect="
          autoConnect && pane.number === 1 && pane.host === asset.id
        "
        :visible="visible"
        :active="active === pane.number"
        :number="pane.number"
        :split="panes.length > 1"
        :font="font"
        @host="
          pane.host = $event;
          pane.dir = '';
        "
        @focus="active = pane.number"
        @remove="remove(pane.number)"
        @connected="(id, pin, requested) => connected(pane, id, pin, requested)"
        @cwd="directories[pane.number] = $event"
        @started="emit('started')"
      />
      <button v-else @click="remove(pane.number)">
        主机已不可用，关闭窗格
      </button>
    </template>
  </div>
  <div class="op-line op-head ssh-tools">
    <button
      v-for="[key, title, icon] in tools"
      :key="key"
      :disabled="!session && !focused?.plink"
      :title="session ? title : focused?.plink ? '建立天玥管理连接并打开' + title : '请使用密码或指定私钥连接'"
      :class="{ chosen: tool === key }"
      @click="selectTool(key)"
    >
      <component :is="icon" />{{ title
      }}<span v-if="key === 'transfers' && pending" class="job-count">{{
        pending
      }}</span>
    </button>
    <span class="spacer" /><small>{{
      focused?.plink
        ? session ? "天玥 · 管理连接" : "点击工具建立天玥管理连接"
        : !focused?.ssh
        ? "系统 OpenSSH · 文件和监控请切换到密码或指定私钥"
        : "终端命令直接执行，无法撤销"
    }}</small>
  </div>
  <SshFileEditor
    v-if="document"
    :key="JSON.stringify([document.owner, document.remote, document.name])"
    :doc="document"
    :tabs="tabs"
    :connected="
      !!session && session === document.session && document.owner === owner
    "
    @switch="document = $event"
    @hide="document = undefined"
    @close="closeDoc"
    @saved="
      closeDoc();
      files?.refresh();
    "
  />
  <div v-if="session && focused" v-show="tool" class="ssh-tray" :key="session">
    <!-- 文件与日志组件有多个根节点，显示状态由外层控制，切换工具时保留各自状态。 -->
    <div class="retained-panel file-retained" v-show="tool === 'files'">
      <div class="op-line" v-if="tabs.length">
        <button
          v-for="d in tabs"
          :key="d.remote + '/' + d.name"
          :title="mask(d.remote)"
          @click="document = d"
        >
          {{ mask(d.name) }}{{ d.draft !== undefined ? " •" : "" }}
        </button>
      </div>
      <SshFiles
        v-if="openedFiles === session"
        ref="files"
        :session="session"
        :host="focused.id"
        :target="hub.describe(focused)"
        :cwd="
          initialMount?.session === session
            ? initialMount.path
            : directories[active] || current.dir || undefined
        "
        @analyze="showDisk"
        @visited="current.dir = $event"
        @directory="targets.get(active)?.changeDirectory($event)"
        @edit="openDoc"
        @follow="
          (path) => {
            tool = 'logs';
            logs?.add(path);
          }
        "
        @queued="tool = 'transfers'"
      />
    </div>
    <div class="retained-panel" v-show="tool === 'logs'">
      <SshLogs
        ref="logs"
        :visible="visible && tool === 'logs'"
        :session="session"
      />
    </div>
    <HostServices
      v-if="tool === 'services'"
      :session="session"
      :target="hub.describe(focused)"
    />
    <TransferCenter
      v-if="tool === 'transfers'"
      :session="session"
      :host="focused.id"
      :target="hub.describe(focused)"
    />
    <HostProcesses
      v-if="tool === 'processes'"
      :session="session"
      :target="hub.describe(focused)"
      @back="tool = 'metrics'"
    />
    <HostForwards
      v-if="tool === 'forwards'"
      :session="session"
      :target="hub.describe(focused)"
    />
    <HostCron
      v-if="tool === 'cron'"
      :session="session"
      :target="hub.describe(focused)"
    />
    <HostDisk
      v-if="tool === 'disk'"
      :session="session"
      :target="hub.describe(focused)"
      :initial="diskRoot"
      @back="tool = 'metrics'"
    />
    <SshMonitor
      @analyze="showDisk"
      @manage="tool = 'processes'"
      v-else-if="tool === 'metrics'"
      :session="session"
      :visible="visible"
    />
    <HostAdmin
      v-else-if="tool === 'admin'"
      :session="session"
      :target="hub.describe(focused)"
    />
    <SshCommands
      v-else-if="tool === 'commands'"
      :asset="focused"
      :session="session"
    />
  </div>
</template>
<style scoped>
.job-count {
  color: var(--accent);
  font-size: var(--small);
  font-variant-numeric: tabular-nums;
}
.file-retained {
  display: flex;
  flex-direction: column;
}
.file-retained > .op-line {
  overflow: auto;
  flex-shrink: 0;
  white-space: nowrap;
}
.retained-panel {
  height: 100%;
  min-height: 0;
}
.ssh-tray {
  flex: 0 0 42%;
  min-height: 0;
  overflow: hidden;
}
.panes {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr);
  flex: 1;
  gap: var(--sm);
  background: var(--line);
  min-height: 0;
  min-width: 0;
}
.columns,
.grid {
  grid-template-columns: repeat(2, minmax(0, 1fr));
}
.rows,
.grid {
  grid-template-rows: repeat(2, minmax(0, 1fr));
}
.grid > :last-child:nth-child(3) {
  grid-column: 1/-1;
}
.ssh-head button {
  padding-inline: var(--gap);
}
.ssh-head,
.ssh-tools {
  flex-wrap: nowrap;
  flex: none;
}
.ssh-tools {
  overflow-x: auto;
  white-space: nowrap;
  border-top: 1px solid var(--line);
  padding-block: var(--sm);
}
.ssh-tools small {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
