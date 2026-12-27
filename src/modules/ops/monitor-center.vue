<script setup lang="ts">
import { computed, ref, watch, nextTick } from "vue";
import { Drawer as ADrawer, Input as AInput, message } from "ant-design-vue";
import { ChartNoAxesCombined, ArrowUpRight } from "lucide-vue-next";
import {
  useMonitoring,
  forecast,
  DAY,
  type RecordPoint,
} from "../../stores/monitoring";
import { useInspection } from "../../stores/inspection";
import { useSites } from "../../stores/sites";
import { useWorkspace } from "../../stores/workspace";
import { useOps } from "../../stores/ops";
import { access } from "../../api/project-access";
import { mask } from "../../api/privacy";
import { names } from "../../api/client";
import { resolveScope } from "../../api/database-scope";
import MetricHistory from "./metric-history.vue";
import ReleaseMetrics from "./release-metrics.vue";

const hub = useOps(),
  ws = useWorkspace(),
  inspection = useInspection(),
  sites = useSites(),
  monitor = useMonitoring();
const props = defineProps<{ env: string }>();
const open = ref(false),
  env = ref("local"),
  selected = ref(""),
  address = ref(""),
  filter = ref(""),
  hours = ref(24);
const tabs = ["资源趋势", "网站与证书", "发布对比", "故障时间线"];
const tab = ref(tabs[0]);
const targets = computed(() =>
  inspection.targets.filter((t) => t.env === env.value),
);
const choices = computed(() =>
  targets.value.filter(
    (t) =>
      ["ssh", "database"].includes(t.kind) &&
      (t.kind === "ssh" || ["mysql", "postgres"].includes(t.profile.kind)),
  ),
);
const current = computed(
  () => choices.value.find((t) => t.id === selected.value) ?? choices.value[0],
);
const history = computed(() =>
  current.value
    ? monitor.series(
        current.value,
        current.value.kind === "ssh" ? "host" : "db",
      )
    : [],
);
const endpoints = computed(() =>
  sites.sites
    .filter((s) => s.env === env.value)
    .map((s) => {
      const records = monitor.series(s, "site"),
        last = records.at(-1);
      return {
        ...s,
        last,
        records,
        availability: records.length
          ? (
              (records.filter(
                (r) => Number(r.values[0]) >= 200 && Number(r.values[0]) < 400,
              ).length *
                100) /
              records.length
            ).toFixed(1) + "%"
          : "—",
      };
    }),
);
const title = (p: RecordPoint) =>
  targets.value.find((t) => t.id === p.id.split("/")[0])?.name ??
  endpoints.value.find((s) => s.id === p.id)?.label ??
  "历史资源";
const events = computed(() =>
  monitor.points
    .filter(
      (p) =>
        p.note &&
        p.env === env.value &&
        p.at >= Date.now() - hours.value * 3600000 &&
        mask(title(p) + " " + p.note)
          .toLowerCase()
          .includes(filter.value.trim().toLowerCase()),
    )
    .reverse(),
);
const limit = ref(100);
watch([env, filter, hours], () => {
  limit.value = 100;
  selected.value = "";
  address.value = "";
});
watch([() => hub.project, () => inspection.ready], () => {
  open.value = false;
  address.value = "";
  filter.value = "";
});
async function show() {
  const project = hub.project;
  if (!inspection.ready) await access(project).catch(() => {});
  await nextTick();
  if (project !== hub.project || !inspection.ready) return;
  env.value = props.env || inspection.targets[0]?.env || "local";
  open.value = true;
}
async function enable() {
  try {
    await sites.enable(address.value.trim(), env.value);
    address.value = "";
  } catch {
    message.warning("请检查地址、是否重复或已达到 10 项上限");
  }
}
async function visit(p: RecordPoint) {
  const t = targets.value.find((t) => t.id === p.id);
  if (p.kind === "site") {
    tab.value = tabs[1];
    return;
  }
  if (!t) {
    const db = resolveScope(ws.saved, p.id);
    if (!db || db.profile.env !== p.env || hub.owner(db.id) !== hub.project) {
      message.info("该资源已移除或已迁移");
      return;
    }
  }
  const a = hub.assets.find((a) => a.id === p.id && a.env === p.env);
  if (a) {
    hub.open(a);
    if (
      a.kind === "docker" &&
      p.kind === "event" &&
      p.tag &&
      /^[a-f0-9]{64}$/.test(p.tag)
    )
      hub.logTarget = { engine: p.id, ids: [p.tag] };
    open.value = false;
    return;
  }
  const db = resolveScope(ws.saved, p.id);
  if (!db || db.profile.env !== p.env || hub.owner(db.id) !== hub.project)
    return;
  const project = hub.project;
  if (!ws.catalogs[db.id]) await ws.connect(db);
  if (
    !ws.catalogs[db.id] ||
    project !== hub.project ||
    !inspection.ready ||
    !open.value
  )
    return;
  ws.create(db.id);
  open.value = false;
  await nextTick();
  if (ws.current.id === p.id && ["mysql", "postgres"].includes(db.profile.kind))
    hub.diagnosticTarget = p.id;
}
</script>
<template>
  <button class="op-stroke" @click="show">
    <ChartNoAxesCombined />监控历史
  </button>
  <a-drawer
    v-model:open="open"
    destroy-on-close
    title="监控历史"
    width="min(95vw,var(--object-drawer))"
  >
    <section v-if="inspection.ready" class="center">
      <header class="op-line">
        <b>{{ mask(hub.title) }}</b>
        <select v-model="env" aria-label="监控环境">
          <option v-for="(name, id) in names" :value="id" :key="id">
            {{ name }}
          </option>
        </select>
        <small>本机加密 · 最长 7 天 · 每项目约 6 MB</small>
      </header>
      <nav class="op-line">
        <button
          v-for="item in tabs"
          :key="item"
          :class="{ primary: tab === item }"
          @click="tab = item"
        >
          {{ item }}
        </button>
      </nav>
      <div v-if="monitor.error" role="alert" class="failure">
        {{ monitor.error }}
        <button v-if="!monitor.ready" @click="monitor.load">重试</button>
      </div>
      <template v-if="tab === tabs[0]">
        <small
          >在自动巡检中勾选资源后每分钟采样。SSH
          需保持连接，空白时段没有记录。</small
        >
        <template v-if="current">
          <select
            aria-label="历史资源"
            :value="current.id"
            @change="selected = ($event.target as HTMLSelectElement).value"
          >
            <option v-for="t in choices" :key="t.id" :value="t.id">
              {{ mask(t.name) }}
            </option>
          </select>
          <MetricHistory
            :points="history"
            :labels="
              current.kind === 'ssh'
                ? [
                    'CPU %',
                    '内存 %',
                    '根盘 %',
                    '可用 KiB',
                    '总量 KiB',
                    '接收 B/s',
                    '发送 B/s',
                  ]
                : ['QPS', 'TPS', '连接数', '锁等待']
            "
          />
          <b v-if="current.kind === 'ssh'">{{ forecast(history) }}</b>
        </template>
        <p v-else>当前环境没有可采样的主机或关系库。</p>
      </template>
      <template v-else-if="tab === tabs[1]">
        <small
          >仅填可安全 GET
          的地址，勿带密钥或参数。每分钟检查一次，不跟随重定向。2xx、3xx
          计为可用。到期前 30
          天提醒。停止或锁定后清除地址，重新添加同一地址可查看历史。</small
        >
        <div class="op-line">
          <a-input
            v-model:value="address"
            placeholder="https://example.invalid/health"
            @pressEnter="enable"
          /><button :disabled="!address.trim()" @click="enable">
            启用检查
          </button>
          <button
            :disabled="sites.busy || !endpoints.length"
            @click="sites.poll"
          >
            检查全部
          </button>
        </div>
        <article v-for="s in endpoints" :key="s.id">
          <div class="op-line">
            <b class="op-grow">{{ mask(s.address) }}</b
            ><button @click="sites.remove(s.id)">停止</button>
          </div>
          <template v-if="s.last"
            ><p :class="{ failure: s.last.warning }">
              {{
                s.last.values[0] ? "HTTP " + s.last.values[0] : "未取得响应"
              }}
              · {{ s.last.values[1] ?? "—" }} ms · 可用率 {{ s.availability }} ·
              {{ s.last.tag || "正常" }}
            </p>
            <small v-if="s.address.startsWith('https:')"
              >证书到期
              {{
                s.last.values[2]
                  ? new Date(s.last.values[2]).toLocaleString()
                  : "无法验证"
              }}</small
            >
            <MetricHistory
              :points="s.records"
              :labels="['状态码', '响应耗时 ms']" /></template
          ><small v-else>等待采样</small>
        </article>
      </template>
      <ReleaseMetrics v-else-if="tab === tabs[2]" :key="env" :env="env" />
      <template v-else>
        <div class="op-line">
          <select v-model.number="hours" aria-label="事件时段">
            <option :value="1">近 1 小时</option>
            <option :value="24">近 24 小时</option>
            <option :value="168">近 7 天</option>
          </select>
          <a-input
            v-model:value="filter"
            allow-clear
            placeholder="筛选资源或事件"
          /><small>{{ events.length }} 条</small>
        </div>
        <small
          >按本机采集时间倒序。点击事件打开对应资源。时间相近不代表互为因果。</small
        >
        <p v-if="!events.length">此时段暂无事件</p>
        <button
          class="event op-line"
          v-for="(p, i) in events.slice(0, limit)"
          :key="i"
          @click="visit(p)"
        >
          <small>{{ new Date(p.at).toLocaleString() }}</small><b>{{
            mask(title(p))
          }}</b
          ><span :class="['op-grow', { failure: p.warning }]">{{
            mask(p.note!)
          }}</span
          ><ArrowUpRight />
        </button>
        <button v-if="events.length > limit" @click="limit += 100">
          查看更多
        </button>
      </template>
    </section>
  </a-drawer>
</template>
<style scoped>
.center {
  display: grid;
  gap: var(--pad);
  grid-template-columns: minmax(0, 1fr);
}
.op-line {
  flex-wrap: wrap;
}
article,
.event {
  padding: var(--pad);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
.event {
  height: auto;
  text-align: left;
  white-space: normal;
  justify-content: flex-start;
}
small {
  color: var(--secondary);
}
.op-line :deep(.ant-input),
.op-line :deep(.ant-input-affix-wrapper) {
  flex: 1;
  min-width: var(--op-input);
}
</style>
