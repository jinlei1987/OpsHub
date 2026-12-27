<script setup lang="ts">
import { ref, computed, watch } from "vue";
import {
  Drawer as ADrawer,
  Modal as AModal,
  Input as AInput,
  Textarea as ATextarea,
  Button as AButton,
  message,
} from "ant-design-vue";
import { Activity } from "lucide-vue-next";
import { api } from "../api/client";
import { mask, isSensitiveName } from "../api/privacy";
import { useWorkspace } from "../stores/workspace";
const ws = useWorkspace(),
  redis = computed(() => ws.current.profile.kind === "redis");
const modes = {
  memory: ["内存", "指标", "数值"],
  commandstats: ["命令统计", "命令", "调用统计"],
  slow: ["慢日志", "ID", "时间", "命令", "耗时 (μs)"],
  keys: ["大 Key 与过期分布", "键", "估算字节", "TTL (秒)"],
  stats: ["集合统计", "指标", "数值"],
  indexes: ["索引", "名称", "字段", "唯一"],
  aggregate: ["聚合管道", "文档"],
  explain: ["执行计划", "阶段", "索引"],
};
type Mode = keyof typeof modes;
const tabs = computed<Mode[]>(() =>
  redis.value
    ? ["memory", "commandstats", "slow", "keys"]
    : ["stats", "indexes", "aggregate", "explain"],
);
const mode = ref<Mode>("memory"),
  open = ref(false),
  busy = ref(false),
  error = ref(""),
  name = ref(""),
  pipeline = ref("[]");
type Output = {
  rows: (string | number | boolean | null)[][];
  ttl?: number[];
  count?: number;
  more?: boolean;
};
const data = ref<Output>(),
  index = ref(""),
  field = ref(""),
  direction = ref(1);
const extra = ref<{ field: string; direction: number }[]>([]),
  unique = ref(false),
  expires = ref(false),
  seconds = ref(86400),
  disposable = ref(false);
watch([name, open], () => {
  extra.value = [];
  unique.value = expires.value = disposable.value = false;
});
const change = ref<{
  extra: { field: string; direction: number }[];
  unique: boolean;
  ttl?: number;
  disposable: boolean;
  index: string;
  keys?: string;
  field: string;
  direction: number;
  name: string;
  id: string;
}>();
let epoch = 0;
watch([() => ws.active, () => ws.current.id], () => (open.value = false));
watch(open, (v) => {
  if (!v) {
    epoch++;
    data.value = change.value = undefined;
    busy.value = false;
    pipeline.value = "[]";
    index.value = field.value = name.value = "";
  }
});
watch(name, () => {
  data.value = undefined;
  error.value = "";
});
function show() {
  open.value = true;
  mode.value = tabs.value[0];
  error.value = "";
  name.value = redis.value ? "" : ws.tab?.executed?.split("\n")[0] || "";
  if (redis.value || name.value) void load();
}
async function load() {
  if (busy.value || (!redis.value && !name.value)) return;
  const request = ++epoch;
  busy.value = true;
  error.value = "";
  data.value = undefined;
  try {
    const out = await api<Output>("execute", {
      id: ws.current.id,
      requestId: crypto.randomUUID(),
      action: redis.value ? "redis_inspect" : "mongo_inspect",
      text: redis.value
        ? mode.value
        : JSON.stringify({
            mode: mode.value,
            name: name.value,
            pipeline: pipeline.value,
          }),
    });
    if (request === epoch) data.value = out;
  } catch (e) {
    if (request === epoch) error.value = mask(String(e));
  } finally {
    if (request === epoch) busy.value = false;
  }
}
function preview(i: string, keys?: string) {
  change.value = {
    id: ws.current.id,
    index: i,
    extra: extra.value.map((v) => ({ ...v })),
    unique: unique.value,
    ttl: expires.value ? seconds.value : undefined,
    disposable: disposable.value,
    keys,
    field: field.value,
    direction: direction.value,
    name: name.value,
  };
}
async function commit() {
  const req = change.value;
  if (!req || busy.value || req.id !== ws.current.id) return;
  busy.value = true;
  try {
    await api("database_admin", {
      id: req.id,
      action: req.keys ? "drop_index" : "create_index",
      options: req,
    });
    message.success("索引操作已完成");
  } catch (e) {
    message.error(mask(String(e)));
  } finally {
    change.value = undefined;
    busy.value = false;
    if (open.value && ws.current.id === req.id) void load();
  }
}
function display(v: unknown, i: number) {
  if (mode.value === "slow" && i === 1)
    return new Date(Number(v) * 1000).toLocaleString();
  const text = String(v ?? "—");
  return isSensitiveName(text) ? "已隐藏" : mask(text);
}
</script>
<template>
  <button @click="show">
    <Activity />{{ redis ? "Redis 诊断" : "MongoDB 工具" }}
  </button>
  <a-drawer
    v-model:open="open"
    :title="ws.connectionName(ws.current.id)"
    width="min(94vw, var(--object-drawer))"
    destroy-on-close
  >
    <div class="tools">
      <nav class="op-line">
        <button
          v-for="tab in tabs"
          :key="tab"
          :class="{ chosen: mode === tab }"
          :disabled="busy"
          @click="
            mode = tab;
            data = undefined;
            error = '';
          "
        >
          {{ modes[tab][0] }}
        </button>
      </nav>
      <div class="op-line">
        <a-input
          v-if="!redis"
          placeholder="集合名称"
          v-model:value="name"
          :disabled="busy"
          class="op-grow"
        /><a-button
          type="primary"
          :disabled="!redis && !name"
          :loading="busy"
          @click="load"
          >{{
            mode === "aggregate" ? "运行只读聚合" : "读取" + modes[mode][0]
          }}</a-button
        >
      </div>
      <template v-if="mode === 'aggregate' || mode === 'explain'"
        ><a-textarea
          v-model:value="pipeline"
          :rows="6"
          :disabled="busy"
          aria-label="聚合管道 JSON"
          @change="data = undefined"
        /><small
          >输入 JSON 数组，例如 [ { "$limit": 10 } ]。最多显示 100
          条，禁用脚本与写入。</small
        ></template
      >
      <div v-if="mode === 'indexes'" class="op-line">
        <a-input
          v-model:value="index"
          class="op-grow"
          placeholder="普通索引名称"
        /><a-input
          v-model:value="field"
          class="op-grow"
          placeholder="单字段路径"
        />
        <select v-model="direction">
          <option :value="1">升序</option>
          <option :value="-1">降序</option>
        </select>
        <a-button
          :disabled="
            busy ||
            !index ||
            !field ||
            !name ||
            extra.some((e) => !e.field) ||
            (expires && !disposable)
          "
          @click="preview(index)"
          >新建索引</a-button
        >
      </div>
      <template v-if="mode === 'indexes'">
        <div class="op-line" v-for="(part, i) in extra" :key="i">
          <a-input
            class="op-grow"
            v-model:value="part.field"
            placeholder="复合索引字段"
          /><select v-model="part.direction">
            <option :value="1">升序</option>
            <option :value="-1">降序</option></select
          ><button @click="extra.splice(i, 1)">移除</button>
        </div>
        <div class="op-line">
          <button
            :disabled="expires || extra.length >= 15"
            @click="extra.push({ field: '', direction: 1 })"
          >
            ＋ 添加索引字段
          </button>
          <label
            ><input type="checkbox" v-model="unique" :disabled="expires" />
            唯一索引</label
          >
          <label
            ><input
              type="checkbox"
              v-model="expires"
              :disabled="unique || !!extra.length"
              @change="disposable = false"
            />
            TTL 索引</label
          >
          <label v-if="expires"
            >过期秒数
            <input
              type="number"
              min="0"
              max="2147483647"
              v-model.number="seconds"
              @input="disposable = false"
          /></label>
        </div>
        <label v-if="expires" class="failure"
          ><input type="checkbox" v-model="disposable" />
          我确认这是非核心集合，允许按日期字段自动永久删除过期文档</label
        >
      </template>
      <small v-if="mode === 'keys'"
        >SCAN 抽样最多 500 个键，展示占用最大的 50 个。TTL 为 -1
        表示永久。</small
      >
      <p v-if="error" role="alert">{{ error }}</p>
      <template v-if="data">
        <div v-if="data.ttl" class="op-line">
          <b>样本 {{ data.count }}</b
          ><span
            v-for="(label, i) in [
              '永久',
              '不足 1 分钟',
              '1 分钟至 1 小时',
              '1 至 24 小时',
              '至少 24 小时',
            ]"
            :key="label"
            >{{ label }} · {{ data.ttl[i] }}</span
          >
        </div>
        <table>
          <thead>
            <tr>
              <th v-for="c in modes[mode].slice(1)" :key="c">{{ c }}</th>
              <th v-if="mode === 'indexes'">操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(row, n) in data.rows" :key="n">
              <td
                v-for="(v, i) in row.slice(0, modes[mode].length - 1)"
                :key="i"
              >
                {{ display(v, i) }}
              </td>
              <td v-if="mode === 'indexes'">
                <span v-if="row[4] != null">TTL {{ row[4] }} 秒</span>
                <button
                  v-if="row[3] === true"
                  class="failure"
                  @click="preview(String(row[0]), String(row[1]))"
                >
                  删除索引
                </button>
              </td>
            </tr>
          </tbody>
        </table>
        <p v-if="!data.rows.length">无匹配记录</p>
        <small v-if="data.more">已达到显示上限，请缩小范围。</small></template
      >
    </div>
    <a-modal
      :open="!!change"
      title="核对索引变更"
      ok-text="继续确认"
      :confirm-loading="busy"
      @cancel="change = undefined"
      @ok="commit"
    >
      <p>{{ ws.connectionName(ws.current.id) }} / {{ change?.name }}</p>
      <p>
        {{ change?.keys ? "删除" : "新建"
        }}{{ !change?.keys && change?.unique ? "唯一" : "" }}索引
        {{ change?.index }} ·
        {{ change?.keys || change?.field + " " + change?.direction }}
      </p>
      <template v-if="change && !change.keys"
        ><p v-for="part in change.extra" :key="part.field">
          {{ mask(part.field) }} {{ part.direction }}
        </p>
        <p v-if="change.ttl != null" class="failure">
          TTL {{ change.ttl }} 秒，将自动永久删除过期文档
        </p></template
      >
      可能影响业务性能，请确认目标和操作时间。</a-modal
    >
  </a-drawer>
</template>
<style scoped>
.tools {
  display: grid;
  gap: var(--pad);
}
.op-line {
  flex-wrap: wrap;
}
.op-grow {
  flex: 1;
  min-width: var(--op-input);
}
table {
  width: 100%;
  text-align: left;
  border-collapse: collapse;
}
td,
th {
  padding: var(--gap);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
textarea,
td {
  font-family: monospace;
}
</style>
