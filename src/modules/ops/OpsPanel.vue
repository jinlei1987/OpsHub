<script setup lang="ts">
import TerminalPane from "./TerminalPane.vue";
import { preview } from "./docker-client";
import { computed, ref, watch } from "vue";
import {
  Activity,
  LoaderCircle,
  Plus,
  Copy,
  Pencil,
  Database,
  ChevronRight,
  Layers3,
  FolderPlus,
} from "lucide-vue-next";
import { useOps, labels, icons, type Kind } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { names, titleOf, type Connection } from "../../api/client";
import { mask } from "../../api/privacy";
import { useResourceHealth } from "../../stores/resource-health";
import AuditCenter from "./audit-center.vue";
import MonitorCenter from "./monitor-center.vue";
import ProjectOverview from "./project-overview.vue";
import InspectionPanel from "./inspection-panel.vue";
import HostDashboard from "./host-dashboard.vue";
import SshConsole from "./SshConsole.vue";
import DockerView from "./DockerView.vue";
import ModelCenter from "./ModelCenter.vue";
import ModelChat from "./ModelChat.vue";
const hub = useOps(),
  ws = useWorkspace();
const emit = defineEmits<{ database: [] }>();
const { check, results, busy, progress } = useResourceHealth();
const filter = ref("");

const dbs = computed(() =>
  ws.saved.filter((c) => hub.owner(c.id) === hub.project),
);
const kinds: Kind[] = ["ssh", "docker"];
const sections = computed(() =>
  Object.entries(names)
    .map(([env, label]) => ({
      env,
      label,
      assets: hub.assets.filter((a) => a.env === env),
      connections: dbs.value.filter((c) => c.profile.env === env),
    }))
    .filter(
      (g) =>
        (g.assets.length || g.connections.length) &&
        (!filter.value || filter.value === g.env),
    ),
);
watch(
  () => hub.project,
  () => (filter.value = ""),
);
function query(c: Connection) {
  if (ws.catalogs[c.id]) ws.create(c.id);
  else void ws.connect(c, true);
}
</script>
<template>
  <div v-if="hub.page === 'home'" class="ops-board">
    <div class="ops-wrap">
      <header class="op-line board-title">
        <div class="op-grow">
          <h1>{{ mask(hub.title) }}</h1>
        </div>
        <button v-if="hub.project" @click="hub.dialog = 'rename'">
          <Pencil />重命名
        </button>
        <button class="primary" @click="hub.requestProject()">
          <FolderPlus />新建项目
        </button>
      </header>
      <div class="op-tiles">
        <button @click="emit('database')" aria-label="添加数据库">
          <Database /><span
            >数据库<strong>{{
              dbs.filter((c) => !filter || c.profile.env === filter).length
            }}</strong></span
          ><Plus />
        </button>
        <button
          v-for="k in kinds"
          :key="k"
          @click="hub.edit(k, undefined, filter || 'dev')"
          :aria-label="'添加' + labels[k]"
        >
          <component :is="icons[k]" /><span
            >{{ labels[k]
            }}<strong>{{
              hub.assets.filter(
                (a) => a.kind === k && (!filter || a.env === filter),
              ).length
            }}</strong></span
          ><Plus />
        </button>
      </div>
      <div class="op-line board-actions">
        <button
          class="op-stroke"
          :disabled="busy || !sections.length"
          @click="
            check(
              sections.flatMap((g) =>
                [...g.connections, ...g.assets].map((t) => t.id),
              ),
            )
          "
        >
          <LoaderCircle v-if="busy" class="spin" /><Activity v-else />检测连接
        </button>
        <InspectionPanel /><MonitorCenter :env="filter" />
        <HostDashboard :key="hub.project" :env="filter" /><AuditCenter
          :key="hub.project"
        /><small role="status">{{ progress }}</small>
      </div>
      <div class="op-line board-filter">
        <h3 class="op-grow">项目资源</h3>
        <button :class="{ chosen: !filter }" @click="filter = ''">全部</button>
        <button
          v-for="(label, id) in names"
          :key="id"
          :class="{ chosen: filter === id }"
          @click="filter = String(id)"
        >
          {{ label }}
        </button>
      </div>
      <ProjectOverview :env="filter" :checks="results" />
      <section v-for="g in sections" :key="g.env" class="op-group">
        <h4>
          {{ g.label }}
          <small>{{ g.assets.length + g.connections.length }}</small>
        </h4>
        <div v-for="a in g.assets" :key="a.id" class="op-line op-row">
          <button
            class="op-grow"
            :title="a.kind === 'ssh' ? '双击新建终端并连接' : '打开'"
            @click="a.kind !== 'ssh' && hub.open(a)"
            @dblclick="hub.openTerminal(a)"
            @keydown.enter.prevent="hub.open(a)"
            @keydown.space.prevent="hub.open(a)"
          >
            <component :is="icons[a.kind]" /><b>{{ mask(a.name) }}</b
            ><small>{{ labels[a.kind] }}</small
            ><span>{{ mask(hub.describe(a)) }}</span>
          </button>
          <button
            :disabled="busy"
            :style="{
              color:
                results[a.id]?.ok === undefined
                  ? 'var(--secondary)'
                  : results[a.id].ok
                    ? 'var(--green)'
                    : 'var(--red)',
            }"
            :title="results[a.id]?.hint || '检测连接'"
            @click="check([a.id])"
          >
            {{ results[a.id]?.label || "检测" }}
          </button>
          <button title="移至项目" @click="hub.move(a.id)"><Layers3 /></button>
          <button title="编辑资源" @click="hub.edit(a.kind, a)">
            <Pencil />
          </button>
          <button v-if="a.kind === 'ssh'" title="复制主机" @click="hub.copyHost(a)">
            <Copy />
          </button>
          <button @click="hub.open(a)">打开<ChevronRight /></button>
        </div>
        <div v-for="c in g.connections" :key="c.id" class="op-line op-row">
          <button class="op-grow" @click="query(c)">
            <Database /><b>{{ mask(c.profile.name) }}</b
            ><small>{{ titleOf(c) }}</small
            ><span>{{ mask(c.profile.database) }}</span>
          </button>
          <button
            :disabled="busy"
            :style="{
              color:
                results[c.id]?.ok === undefined
                  ? 'var(--secondary)'
                  : results[c.id].ok
                    ? 'var(--green)'
                    : 'var(--red)',
            }"
            :title="results[c.id]?.hint || '检测连接'"
            @click="check([c.id])"
          >
            {{ results[c.id]?.label || "检测" }}
          </button>
          <button title="移至项目" @click="hub.move(c.id)">
            <Layers3 />
          </button>
          <button @click="query(c)">查询<ChevronRight /></button>
        </div>
      </section>
      <div class="ops-empty" v-if="!sections.length">
        <Layers3 />
        <h3>{{ filter ? "该环境暂无资源" : "从一个资源开始" }}</h3>
        <p>点击上方卡片添加资源，或右键已有数据库连接，选择「移至项目」。</p>
        <button
          class="op-stroke"
          @click="hub.edit('ssh', undefined, filter || 'dev')"
        >
          <Plus />添加 SSH 主机
        </button>
      </div>
    </div>
  </div>
  <KeepAlive><ModelCenter v-if="hub.page === 'models'" /></KeepAlive>
  <section
    class="op-session"
    v-for="tab in hub.tabs"
    v-show="hub.page === tab.key"
    :key="tab.key"
  >
    <SshConsole
      v-if="tab.asset.kind === 'ssh'"
      :asset="tab.asset"
      :tab-key="tab.key"
      :focus-id="tab.focusId"
      :auto-connect="tab.autoConnect"
      @started="hub.consumeConnect(tab.key)"
    />
    <TerminalPane
      v-else-if="tab.dockerShell"
      :asset="
        hub.state.assets.find(
          (a) =>
            a.kind === 'ssh' &&
            a.id === tab.asset.via &&
            a.project === tab.asset.project &&
            a.env === tab.asset.env,
        ) || tab.asset
      "
      :docker="tab.dockerShell"
      :hosts="[]"
      :tab-key="tab.key"
      :visible="hub.page === tab.key"
      :auto-connect="tab.autoConnect"
      :number="1"
      active
      :font="14"
      :split="false"
      @started="hub.consumeConnect(tab.key)"
      @reopen="
        async () => {
          if (
            await preview(
              '重新进入容器',
              tab.asset.name +
                ' · ' +
                tab.dockerShell!.name +
                ' · ' +
                tab.dockerShell!.shell,
            )
          ) {
            const t = hub.opened.find((t) => t.key === tab.key);
            if (t) t.autoConnect = true;
          }
        }
      "
    />
    <DockerView
      v-else-if="tab.asset.kind === 'docker'"
      :asset="tab.asset"
      :visible="hub.page === tab.key"
      :tab-key="tab.key"
    />
    <ModelChat v-else :asset="tab.asset" />
  </section>
</template>

<style scoped>
.board-actions {
  margin-top: var(--lg);
  flex-wrap: wrap;
}
.board-actions small {
  color: var(--secondary);
}
</style>
