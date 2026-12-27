<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Modal, Modal as AModal, Input as AInput } from "ant-design-vue";
import { useOps } from "../stores/ops";
import { useWorkspace } from "../stores/workspace";
import { useActivities } from "../stores/activities";
import {
  useTransfers,
  activeJob,
  sizeLabel,
  type Transfer,
} from "../stores/ssh-transfers";
import { api } from "../api/client";
import { mask } from "../api/privacy";
import { unlocked } from "../api/project-access";
const hub = useOps(),
  ws = useWorkspace(),
  activities = useActivities(),
  queue = useTransfers();
const mode = ref(""),
  text = ref(""),
  active = ref(0),
  onlyRunning = ref(false);
type Item = { label: string; kind: string; go: () => void };
const shortcuts = ref<Item[]>([]);
let generation = 0;
function show(page: string) {
  text.value = "";
  mode.value = page;
  active.value = 0;
}
defineExpose({ show });
watch(
  [mode, () => [...unlocked].join("|"), () => hub.shells.length],
  async () => {
    const n = ++generation;
    shortcuts.value = [];
    if (mode.value !== "search") return;
    for (const p of hub.projects) {
      if (!unlocked.has(p.id)) continue;
      const shell = hub.shells.find((s) =>
        hub.state.assets.some((a) => a.id === s.assetId && a.project === p.id),
      );
      if (!shell) continue;
      const asset = hub.state.assets.find((a) => a.id === shell.assetId)!;
      try {
        const raw = localStorage.getItem("ssh-commands-v1:" + p.id);
        if (!raw) continue;
        const bytes = await api<number[]>("ssh_book", {
          session: shell.session,
          seal: false,
          data: JSON.parse(raw),
        });
        if (n !== generation) return;
        const rows = JSON.parse(
          new TextDecoder().decode(new Uint8Array(bytes)),
        );
        for (const row of rows)
          shortcuts.value.push({
            kind: "快捷命令",
            label: mask([p.name, asset.name, row.group, row.name].join(" / ")),
            go() {
              if (shell.tabKey) hub.activate(shell.tabKey);
              else hub.open(asset);
              hub.commandTarget = {
                session: shell.session,
                command: row.command,
              };
            },
          });
      } catch {
        continue;
      }
    }
  },
);
const results = computed(() => {
  const rows: Item[] = [],
    q = text.value.trim().toLowerCase();
  function add(kind: string, label: string, go: () => void) {
    label = mask(label);
    if (rows.length < 150 && (kind + " " + label).toLowerCase().includes(q))
      rows.push({ label, kind, go });
  }
  for (const p of hub.projects) add("项目", p.name, () => hub.overview(p.id));
  for (const a of hub.state.assets) {
    if (a.kind === "model") continue;
    const label = [hub.projectName(a.project), a.env, a.name].join(" / ");
    add(a.kind === "ssh" ? "服务器" : "Docker", label, () => hub.open(a));
    if (unlocked.has(a.project))
      for (const c of hub.containerIndex[a.id] || [])
        add("容器", label + " / " + c.name, () => {
          hub.open(a);
          hub.containerTarget = { engine: a.id, id: c.id };
        });
  }
  for (const f of ws.favorites)
    if (f.id === "demo" || unlocked.has(hub.owner(f.id)))
      add(
        "收藏 SQL",
        [ws.connectionName(f.id), f.folder, f.name].filter(Boolean).join(" / "),
        () => ws.create(f.id, f.name, f.text),
      );
  for (const r of shortcuts.value) add(r.kind, r.label, r.go);
  for (const root of ws.roots) {
    const owner = hub.owner(root.id);
    for (const db of ws.databases(root))
      for (const c of ws.schemas(db)) {
        const label = [
          hub.projectName(owner),
          c.profile.env,
          c.profile.name,
          c.profile.database,
          c.profile.schema,
        ]
          .filter(Boolean)
          .join(" / ");
        add("数据库", label, () => ws.create(c.id));
        const cat = ws.catalogs[c.id];
        if (
          !cat ||
          (c.id !== "demo" && !unlocked.has(owner)) ||
          c.profile.kind === "redis"
        )
          continue;
        for (const name of [
          ...new Set([...cat.objects, ...(cat.views || [])]),
        ]) {
          if (rows.length >= 150) break;
          add(
            cat.views?.includes(name)
              ? "视图"
              : c.profile.kind === "mongo"
                ? "集合"
                : "表",
            label + " / " + name,
            () => {
              void ws.preview(c, name);
            },
          );
        }
      }
  }
  return rows;
});
watch(text, () => (active.value = 0));
function choose(item?: Item) {
  if (!item) return;
  mode.value = "";
  item.go();
}
function move(step: number) {
  const count = results.value.length;
  if (!count) return;
  active.value = (active.value + step + count) % count;
  document
    .getElementById("match-" + active.value)
    ?.scrollIntoView({ block: "nearest" });
}
function target(id: string) {
  return mask(
    hub.state.assets.find((a) => a.id === id)?.name ||
      ws.connectionName(id) ||
      "",
  );
}
function cancel(job: Transfer) {
  Modal.confirm({
    title: "取消传输",
    content: target(job.host) + " · 已完成的文件不会撤回。",
    okText: "确认取消",
    cancelText: "继续传输",
    onOk: () => queue.control(job, "cancel"),
  });
}
const jobs = computed(() =>
  activities.jobs.filter((j) => !onlyRunning.value || !j.end),
);
const transfers = computed(() =>
  queue.jobs.filter((j) => !onlyRunning.value || activeJob(j)),
);
</script>
<template>
  <a-modal
    :open="!!mode"
    :footer="null"
    destroy-on-close
    :title="mode === 'search' ? '全局搜索' : '任务中心'"
    @cancel="mode = ''"
    width="min(92vw,48rem)"
  >
    <section
      v-if="mode === 'search'"
      @keydown.down.prevent="move(1)"
      @keydown.up.prevent="move(-1)"
    >
      <a-input
        autofocus
        v-model:value="text"
        placeholder="搜索项目、数据库、表、服务器、容器、收藏 SQL 或快捷命令"
        @pressEnter="choose(results[active])"
      />
      <small
        >显示前 150 项 · 目录使用已加载数据，命令需要该项目已有 SSH 会话</small
      >
      <div class="rows">
        <button
          v-for="(r, i) in results"
          :id="'match-' + i"
          :key="i"
          :class="{ chosen: i === active }"
          @click="choose(r)"
        >
          <small>{{ r.kind }}</small
          >{{ r.label }}
        </button>
        <p v-if="!results.length">未找到匹配项</p>
      </div>
    </section>
    <section v-else>
      <label><input type="checkbox" v-model="onlyRunning" />只看进行中</label> ·
      本次运行，最近 100 条操作及 SSH 传输
      <div class="rows">
        <div v-for="j in transfers" :key="j.id" class="op-line">
          {{ target(j.host) }} ·
          {{ j.request.action === "upload" ? "上传" : "下载" }}
          {{ sizeLabel(j.bytes) }} / {{ sizeLabel(j.total) }}
          {{ j.paused ? "已暂停" : j.phase }}
          <template v-if="activeJob(j)"
            ><button
              :disabled="j.pending"
              @click="queue.control(j, j.paused ? 'resume' : 'pause')"
            >
              {{ j.paused ? "继续" : "暂停" }}</button
            ><button :disabled="j.pending" @click="cancel(j)">
              取消
            </button></template
          >
        </div>
        <div class="op-line" v-for="j in jobs" :key="j.key">
          <small>{{ new Date(j.start).toLocaleTimeString() }}</small
          ><b>{{ j.label }}</b
          >{{ target(j.target) }}<span class="spacer" />{{ j.state
          }}<small v-if="j.end"
            >{{ ((j.end - j.start) / 1000).toFixed(1) }} s</small
          >
        </div>
        <p v-if="!jobs.length && !transfers.length">暂无任务</p>
      </div>
    </section></a-modal
  >
</template>
<style scoped>
.rows {
  max-height: 55vh;
  overflow: auto;
  display: grid;
  gap: var(--sm);
  margin-top: var(--lg);
}
.rows > button,
.rows > div {
  text-align: left;
  padding: var(--gap);
  display: flex;
  gap: var(--lg);
  align-items: center;
  overflow-wrap: anywhere;
}
.rows small {
  min-width: var(--op-preview);
}
.rows > button.chosen {
  color: var(--accent);
  background: var(--hover);
}
</style>
