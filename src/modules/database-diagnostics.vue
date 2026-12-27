<script setup lang="ts">
import { ref, computed, watch, onBeforeUnmount } from "vue";
import {
  Drawer as ADrawer,
  Input as AInput,
  Spin as ASpin,
  Modal as AModal,
  message,
} from "ant-design-vue";
import { Activity, RefreshCw } from "lucide-vue-next";
import { api, names } from "../api/client";
import { codeOnly } from "../api/sql";
import { mask } from "../api/privacy";
import { useOps } from "../stores/ops";
import { useWorkspace } from "../stores/workspace";
import MetricHistory from "./ops/metric-history.vue";
import { useMonitoring, diffCatalog } from "../stores/monitoring";
const monitor = useMonitoring();
const props = defineProps<{ statement: () => string }>();
const ws = useWorkspace();
const mysql = computed(() => ws.current.profile.kind === "mysql");
const open = ref(false),
  busy = ref(false),
  error = ref(""),
  search = ref(""),
  time = ref(""),
  auto = ref(false);
const modes = {
  sessions: "会话",
  locks: "锁等待",
  slow: "慢查询",
  estimate: "执行计划",
  replication: "主从复制",
  metrics: "性能趋势",
  health: "健康检查",
  catalog: "结构追踪",
};
type Mode = keyof typeof modes;
const mode = ref<Mode>("sessions");
const columns = computed(
  () =>
    ({
      replication: mysql.value
        ? [
            "复制通道",
            "IO 线程",
            "SQL 线程",
            "延迟 (s)",
            "IO 错误码",
            "SQL 错误码",
          ]
        : ["角色", "传输状态", "同步 / 回放", "回放延迟 (s)", "积压 (B)", ""],
      metrics: ["累计语句", "累计事务", "连接", "锁等待", "统计时长 (s)"],
      health: ["检查项", "对象", "数值", "单位"],
      catalog: ["类型", "表", "名称", "原定义", "本次定义"],
      sessions: [
        "会话 ID",
        "库名",
        mysql.value ? "命令" : "状态",
        mysql.value ? "状态" : "等待事件",
        "状态时长 (s)",
        "语句类型",
      ],
      locks: [
        "等待会话",
        "阻塞会话",
        mysql.value ? "锁定表" : "数据库",
        mysql.value ? "等待时长 (s)" : "查询时长 (s)",
        "阻塞事务 (s)",
      ],
      slow: [
        "语句指纹",
        "库名",
        "次数",
        "平均 (ms)",
        "最大 (ms)",
        mysql.value ? "扫描行" : "处理行",
      ],
      estimate: ["操作", "表", "索引", "预计行数", "累计成本"],
    })[mode.value],
);
const scope = computed(() => ({
  id: ws.current.id,
  env: ws.current.profile.env,
}));
const snapshots = computed(() => monitor.series(scope.value, "catalog"));
const previous = ref(0);
const catalog = ref<string[][]>([]);
function compare() {
  const prior = snapshots.value.find((p) => p.at === previous.value);
  all.value = prior?.rows ? diffCatalog(prior.rows, catalog.value) : [];
}
function capture() {
  try {
    if (hub.owner(ws.current.id) !== hub.project || !monitor.ready)
      throw Error("请先解锁当前连接所属项目");
    monitor.add(hub.project, {
      ...scope.value,
      kind: "catalog",
      rows: catalog.value,
      values: [],
      note: "保存结构快照 · " + all.value.length + " 项差异",
    });
    previous.value = snapshots.value.at(-1)!.at;
    compare();
  } catch (e) {
    error.value = String(e);
  }
}
const all = ref<string[][]>([]);
const samples = ref<{ time: string; rows: string[][] }[]>([]),
  baseline = ref<string[][]>([]),
  fingerprint = ref("");
const trend = computed(() =>
  samples.value
    .map((s) => ({
      time: s.time,
      ms: Number(s.rows.find((r) => r[0] === fingerprint.value)?.[3] ?? NaN),
    }))
    .filter((s) => Number.isFinite(s.ms)),
);
const scans = computed(() =>
  all.value
    .filter((r) => /seq scan|^all$|table scan/i.test(r[1]))
    .map((r) => r[2]),
);
const indexHints = ref<string[]>([]);
function candidateColumns(statement: string) {
  const code = codeOnly(statement);
  if (!/\bwhere\b/i.test(code) || /\b(join|union|or|with)\b/i.test(code))
    return [];
  const clause = code
    .split(/\bwhere\b/i)[1]
    .split(/\b(group|order|limit|having)\b/i)[0];
  const terms = [
    ...clause.matchAll(
      /(?:^|\band\b)\s*(?:\w+\.)?([a-z_]\w*)\s*(=|in\b|>=?|<=?)/gi,
    ),
  ];
  return Array.from(
    new Set(
      terms
        .sort((a, b) => Number(/[<>]/.test(a[2])) - Number(/[<>]/.test(b[2])))
        .map((x) => x[1]),
    ),
  ).slice(0, 4);
}
const maxRows = computed(() =>
  Math.max(1, ...all.value.map((r) => Number(r[4]) || 0)),
);
const rows = computed(() =>
  all.value.filter((row) =>
    row.join(" ").toLowerCase().includes(search.value.trim().toLowerCase()),
  ),
);
// 由等待方沿边追溯，遇到循环或分叉时保留原表的全部边。
const chains = computed(() => {
  if (mode.value !== "locks") return [];
  const next = new Map<string, Set<string>>();
  for (const [wait, block] of all.value) {
    if (!next.has(wait)) next.set(wait, new Set());
    next.get(wait)!.add(block);
  }
  const lines = new Set<string>();
  for (const [wait, block] of rows.value) {
    const path = [wait, block];
    let at = block;
    while (next.has(at) && !path.slice(0, -1).includes(at)) {
      const parents = next.get(at)!;
      if (parents.size !== 1) {
        path.push("多个阻塞源");
        break;
      }
      at = [...parents][0];
      path.push(at);
    }
    if (path.slice(0, -1).includes(at)) path.push("循环");
    lines.add(path.join(" → "));
  }
  return [...lines];
});
let timer: ReturnType<typeof setTimeout> | undefined,
  requestId = "";
function stop() {
  clearTimeout(timer);
  if (requestId) void api("cancel", { requestId }).catch(() => {});
  requestId = "";
  busy.value = false;
}
async function load() {
  stop();
  if (!open.value) return;
  const text = mode.value === "estimate" ? props.statement() : mode.value;
  error.value = "";
  if (!text) {
    error.value = "请在查询页选中 SELECT 语句或将光标放在语句内";
    return;
  }
  const id = (requestId = crypto.randomUUID());
  busy.value = true;
  try {
    const data = await api<{ rows: string[][] }>("execute", {
      id: ws.current.id,
      requestId: id,
      action: mode.value === "estimate" ? "estimate" : "diagnostic",
      text,
    });
    if (requestId !== id) return;
    all.value = data.rows.map((r) =>
      r.map((v, i) => (mode.value === "locks" && i >= 5 ? v : mask(v))),
    );
    if (mode.value === "metrics" && data.rows.length)
      monitor.metrics(hub.owner(ws.current.id), scope.value, data.rows[0]);
    if (mode.value === "catalog") {
      catalog.value = data.rows;
      previous.value = snapshots.value.at(-1)?.at ?? 0;
      compare();
    }
    if (mode.value === "replication") {
      const bad = data.rows.some((r) =>
        mysql.value
          ? r[1] !== "—" && (r[1] !== "Yes" || r[2] !== "Yes")
          : r[1] === "无活跃接收器" || r[2] === "暂停回放",
      );
      const last = monitor.series(scope.value, "event", "replication").at(-1);
      if (bad !== !!last?.warning && data.rows.some((r) => r[1] !== "—"))
        monitor.notice(
          hub.owner(ws.current.id),
          scope.value,
          bad ? "复制通道停止或回放暂停" : "复制通道恢复",
          bad,
          "replication",
        );
    }
    if (mode.value === "estimate") indexHints.value = candidateColumns(text);
    time.value = new Date().toLocaleTimeString();
    if (mode.value === "slow") {
      samples.value = [
        ...samples.value.slice(-29),
        { time: time.value, rows: all.value },
      ];
      if (!fingerprint.value) fingerprint.value = all.value[0]?.[0] || "";
    }
  } catch (e) {
    if (requestId !== id) return;
    error.value = String(e);
    all.value = [];
    if (error.value === "需要重新认证") {
      open.value = false;
      ws.login = ws.current;
    }
  } finally {
    if (requestId === id) {
      requestId = "";
      busy.value = false;
      if (auto.value && mode.value !== "estimate" && !error.value)
        timer = setTimeout(load, 5000);
    }
  }
}
const proposal = ref<{
  pid: string;
  transaction: string;
  statement: string;
  terminate: boolean;
  id: string;
}>();
function preview(row: string[], terminate: boolean) {
  auto.value = false;
  proposal.value = {
    id: ws.current.id,
    pid: row[1],
    transaction: row[5],
    statement: row[6],
    terminate,
  };
}
async function submit() {
  const req = proposal.value;
  if (!req || busy.value || req.id !== ws.current.id) return;
  busy.value = true;
  try {
    await api("database_admin", {
      id: req.id,
      action: req.terminate ? "end_blocker" : "cancel_blocker",
      options: req,
    });
    message.success("已发送信号，请刷新核对阻塞状态");
  } catch (e) {
    message.error(String(e));
  } finally {
    busy.value = false;
    proposal.value = undefined;
    if (open.value) void load();
  }
}
function select(next: Mode) {
  if (next === "catalog") auto.value = false;
  mode.value = next;
  all.value = [];
  search.value = "";
  time.value = "";
  void load();
}
watch(auto, () => {
  if (auto.value) void load();
  else clearTimeout(timer);
});
watch([() => ws.current.id, () => ws.active], () => {
  open.value = false;
});
watch(
  open,
  (v) => {
    if (!v) {
      samples.value = [];
      baseline.value = [];
      fingerprint.value = "";
      proposal.value = undefined;
      stop();
      auto.value = false;
      all.value = [];
    }
  },
  { flush: "sync" },
);
const hub = useOps();
watch(
  () => hub.diagnosticTarget,
  (id) => {
    if (!id || id !== ws.current.id) return;
    hub.diagnosticTarget = "";
    open.value = true;
    select("locks");
  },
  { immediate: true },
);
onBeforeUnmount(stop);
</script>
<template>
  <button
    @click="
      open = true;
      select('sessions');
    "
  >
    <Activity />数据库诊断
  </button>
  <a-drawer
    v-model:open="open"
    title="数据库诊断"
    width="min(94vw, var(--object-drawer))"
    destroy-on-close
  >
    <div class="diagnostic">
      <header class="op-line">
        <b
          >{{ mask(ws.current.profile.name) }} ·
          {{ names[ws.current.profile.env] }}</b
        ><span class="spacer" /><small>{{ time }}</small>
        <label v-if="mode !== 'estimate' && mode !== 'catalog'"
          ><input type="checkbox" v-model="auto" /> 每 5 秒刷新</label
        ><button :disabled="busy" @click="load" title="刷新诊断">
          <RefreshCw />刷新
        </button>
      </header>
      <nav class="op-line">
        <button
          v-for="(name, key) in modes"
          :key="key"
          :class="{ chosen: mode === key }"
          :disabled="key === 'estimate' && ws.tab?.view !== 'query'"
          @click="select(key)"
        >
          {{ name }}
        </button>
        <span class="spacer" /><a-input
          v-model:value="search"
          allow-clear
          placeholder="筛选当前结果"
        />
      </nav>
      <small v-if="mode === 'replication'">{{
        mysql
          ? "检查当前实例作为副本的通道。IO 和 SQL 应为 Yes，延迟缺失不代表零。"
          : "发送端展示回放延迟，接收端显示本地积压。无可见进程不能证明所有副本在线。"
      }}</small>
      <small v-else-if="mode === 'metrics'"
        >至少两次采样计算速率。{{
          mysql
            ? "实例级 Questions 与显式提交和回滚计数。"
            : "当前库统计，QPS 依赖 pg_stat_statements。"
        }}
        缺失指标显示 —。</small
      >
      <small v-else-if="mode === 'health'"
        >展示超过 60
        秒的事务、统计期零读取索引及空间回收线索。仅供排查，不自动优化。</small
      >
      <div class="op-line" v-else-if="mode === 'catalog'">
        <select
          aria-label="历史结构"
          v-model.number="previous"
          @change="compare"
        >
          <option :value="0">选择基线</option>
          <option
            v-for="s in [...snapshots].reverse()"
            :key="s.at"
            :value="s.at"
          >
            {{ new Date(s.at).toLocaleString() }}
          </option>
        </select>
        <button :disabled="busy || !!error || !monitor.ready" @click="capture">
          保存结构快照</button
        ><small
          >{{ catalog.length }} 条字段与索引 ·
          {{ previous ? all.length + " 项差异" : "请先保存基线" }} ·
          不含默认值</small
        >
      </div>
      <small v-else-if="mode === 'slow'"
        >按平均耗时排列前 100 项，统计自服务器上次重置以来的数据。{{
          mysql
            ? "依赖 performance_schema。"
            : "仅当前库，依赖 public.pg_stat_statements。"
        }}</small
      >
      <small v-else-if="mode === 'estimate'"
        >按选区或光标所在语句估算，条形表示相对预估行数。不会运行 EXPLAIN
        ANALYZE。</small
      >
      <small v-else
        >最多显示 200 项，可见范围取决于账号权限。{{
          mode === "locks" && mysql ? "仅展示 InnoDB 锁等待。" : ""
        }}</small
      >
      <p v-if="error" role="alert">{{ error }}</p>
      <a-spin v-else-if="busy && !all.length" />
      <div v-else class="grid">
        <MetricHistory
          v-if="mode === 'metrics'"
          :points="monitor.series(scope, 'db')"
          :labels="['QPS', 'TPS', '连接数', '锁等待']"
        />
        <small
          class="failure"
          v-if="monitor.error && ['metrics', 'catalog'].includes(mode)"
          >{{ monitor.error }}</small
        >
        <details v-if="chains.length" open>
          <summary>等待会话 → 阻塞源 · {{ chains.length }} 条路径</summary>
          <div v-for="line in chains" :key="line">{{ line }}</div>
        </details>
        <div v-if="mode === 'slow' && all.length">
          平均耗时趋势 · 最近 30 次采样
          <select v-model="fingerprint">
            <option v-for="r in all" :key="r[0]">{{ r[0] }}</option>
          </select>
          <div class="op-line">
            <meter
              v-for="(s, i) in trend"
              :key="i"
              :value="s.ms"
              :max="Math.max(1, ...trend.map((x) => x.ms))"
              :title="s.time + ' · ' + s.ms + ' ms'"
            />{{ trend.at(-1)?.ms }} ms
          </div>
        </div>
        <template v-if="mode === 'estimate' && all.length">
          <button @click="baseline = all">设为对比基线</button>
          <p v-if="scans.length">
            检测到全表扫描 {{ scans.join("、") }}。检查 WHERE 和 JOIN
            的等值列及现有联合索引左前缀，小表先比较成本。<span
              v-if="scans.length === 1 && indexHints.length"
              >可优先评估索引列（{{
                indexHints.join("，")
              }}），请先检查重复索引和区分度。</span
            >
          </p>
          <details open v-if="baseline.length">
            <summary>变更前 · 操作 / 表 / 索引 / 行数 / 成本</summary>
            <div v-for="(r, i) in baseline" :key="i">
              {{ r.slice(1).join(" · ") }}
              <span
                v-if="
                  all[i]?.[2] === r[2] &&
                  Number.isFinite(Number(r[5])) &&
                  Number.isFinite(Number(all[i][5]))
                "
              >
                · 成本变化
                {{ (Number(all[i][5]) - Number(r[5])).toFixed(2) }}</span
              >
            </div>
            当前计划 ↓
          </details>
        </template>
        <table>
          <thead>
            <tr>
              <th v-for="c in columns" :key="c">{{ c }}</th>
              <th v-if="mode === 'locks'">阻塞源操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(row, n) in rows" :key="n">
              <td
                v-for="(v, i) in mode === 'estimate'
                  ? row.slice(1)
                  : row.slice(0, columns.length)"
                :key="i"
                :title="mask(v)"
              >
                <template v-if="mode === 'estimate' && i === 0"
                  ><span
                    :style="{
                      paddingLeft: 'calc(var(--pad) * ' + row[0] + ')',
                    }"
                    >{{ +row[0] ? "↳ " : "" }}</span
                  ></template
                >
                <span
                  v-if="mode === 'estimate' && i === 3"
                  class="bar"
                  :style="{ width: ((Number(v) || 0) * 100) / maxRows + '%' }"
                ></span>
                <span>{{ mask(v) }}</span>
              </td>
              <td v-if="mode === 'locks'">
                <button
                  :disabled="
                    busy || !row[6] || row[6] === '—' || row[5] === '—'
                  "
                  @click="preview(row, false)"
                >
                  取消查询
                </button>
                <button
                  :disabled="busy || !row[5] || row[5] === '—'"
                  class="failure"
                  @click="preview(row, true)"
                >
                  结束会话
                </button>
              </td>
            </tr>
          </tbody>
        </table>
        <p v-if="!rows.length">当前权限下没有匹配的记录</p>
      </div>
    </div>
    <a-modal
      :open="!!proposal"
      title="确认处理阻塞源"
      :confirm-loading="busy"
      ok-text="继续核对"
      @ok="submit"
      @cancel="proposal = undefined"
    >
      <p>
        {{ ws.connectionName(ws.current.id) }} ·
        {{ names[ws.current.profile.env] }} · 阻塞会话 {{ proposal?.pid }}
      </p>
      <p>
        {{
          proposal?.terminate
            ? "结束会话将断开客户端，未提交事务可能回滚。"
            : "仅取消当前语句，未结束的事务仍可能持锁。"
        }}
      </p></a-modal
    >
  </a-drawer>
</template>
<style scoped>
.diagnostic {
  height: 100%;
  display: flex;
  flex-direction: column;
  gap: var(--pad);
}
nav :deep(.ant-input-affix-wrapper) {
  width: var(--op-input);
}
nav,
header {
  white-space: nowrap;
  flex-wrap: wrap;
}
small {
  color: var(--secondary);
}
.grid {
  overflow: auto;
  flex: 1;
}
table {
  border-spacing: 0;
  width: 100%;
  font-variant-numeric: tabular-nums;
}
td,
th {
  padding: var(--gap) var(--pad);
  white-space: nowrap;
  text-align: left;
  border-bottom: 1px solid var(--line);
  max-width: var(--op-input);
  overflow: hidden;
  text-overflow: ellipsis;
  position: relative;
}
th {
  position: sticky;
  top: 0;
  z-index: 1;
  background: var(--wash);
}
tr:hover {
  background: var(--hover);
}
span {
  position: relative;
}
.bar {
  position: absolute;
  background: var(--tint);
  inset: var(--sm) auto var(--sm) 0;
  border-left: solid var(--sm) var(--accent);
}
p[role="alert"] {
  color: var(--red);
}
</style>
