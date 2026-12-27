<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Select as ASelect, Pagination as APagination } from "ant-design-vue";
import { displayResult, mask, isSensitiveName } from "../api/privacy";
import { useWorkspace } from "../stores/workspace";
import { useOps } from "../stores/ops";
const ws = useWorkspace(),
  hub = useOps();
const choices = computed(() =>
  ws.tabs
    .filter(
      (t) =>
        t.view === "query" &&
        t.result &&
        !t.running &&
        !t.outdated &&
        !t.stale &&
        !t.error &&
        hub.owner(t.id) === hub.project,
    )
    .map((t) => ({
      value: t.key,
      label: mask(
        [ws.resolve(t.id)?.profile.env, ws.connectionName(t.id), t.name].join(
          " · ",
        ),
      ),
      tab: t,
    })),
);
const options = computed(() =>
  choices.value.map(({ value, label }) => ({ value, label })),
);
const right =
  choices.value.find((c) => c.value === ws.tab?.key) ?? choices.value.at(-1);
const other = choices.value.filter((c) => c.value !== right?.value);
const left =
  other.filter((c) => c.tab.id === right?.tab.id).at(-1) ?? other.at(-1);
const a = ref(left?.value),
  b = ref(right?.value),
  keys = ref<string[]>([]),
  page = ref(1);
const pair = computed(() =>
  [a.value, b.value].map((k) => choices.value.find((c) => c.value === k)?.tab),
);
const common = computed(() => {
  const [l, r] = pair.value;
  return (
    l?.result?.columns
      .filter(
        (name) => r?.result?.columns.includes(name) && !isSensitiveName(name),
      )
      .map((value) => ({ value, label: mask(value) })) || []
  );
});
watch(pair, () => {
  keys.value = [];
});
type Change = {
  type: string;
  key: string;
  column: string;
  before: string;
  after: string;
};
const diff = computed(() => {
  const [l, r] = pair.value;
  if (!l || !r || l === r) return "请选择当前项目的两个不同查询结果";
  if (
    pair.value.some(
      (t) => t?.cursor || t?.streaming || t?.result?.more || t?.result?.skipped,
    )
  )
    return "结果不完整，请先加载全部行";
  const [x, y] = [displayResult(l.result!), displayResult(r.result!)];
  if ([x, y].some((t) => new Set(t.columns).size !== t.columns.length))
    return "存在同名列，请先指定别名";
  if (!common.value.length) return "两个结果没有同名的可用键字段";
  if (!keys.value.length) return "选择一个或多个唯一键字段，以左侧为基准";
  const changes: Change[] = [],
    count = { 新增: 0, 删除: 0, 修改: 0 };
  const fields = [...new Set([...x.columns, ...y.columns])];
  const indexed = [x, y].map((t) => {
    const positions = keys.value.map((k) => t.columns.indexOf(k)),
      rows = new Map<string, (string | null)[]>();
    for (const row of t.rows) {
      const values = positions.map((i) => row[i]);
      const k = JSON.stringify(values);
      if (values.some((v) => v == null || v.includes("*")) || rows.has(k))
        return;
      rows.set(k, row);
    }
    return rows;
  });
  const [left, right] = indexed;
  if (!left || !right) return "键值含 NULL、星号或重复，请更换唯一键";
  const show = (v: string | null | undefined) =>
    v === undefined ? "无此列" : v === null ? "NULL" : JSON.stringify(v);
  const columns = fields.map((f) => [
    x.columns.indexOf(f),
    y.columns.indexOf(f),
  ]);
  for (const key of new Set([...left.keys(), ...right.keys()])) {
    const old = left.get(key),
      next = right.get(key);
    const type = !old ? "新增" : !next ? "删除" : "修改";
    let changed = false;
    columns.forEach(([i, j], n) => {
      if (old?.[i] === next?.[j]) return;
      changed = true;
      changes.push({
        type,
        key,
        column: mask(fields[n]),
        before: old ? show(old[i]) : "—",
        after: next ? show(next[j]) : "—",
      });
    });
    if (changed) count[type]++;
  }
  return { count, changes };
});
watch(diff, () => (page.value = 1));
</script>
<template>
  <div class="op-line">
    <ASelect
      v-model:value="a"
      aria-label="左侧查询"
      :options="options"
      placeholder="左侧查询"
    /><span>→</span
    ><ASelect
      v-model:value="b"
      aria-label="右侧查询"
      :options="options"
      placeholder="右侧查询"
    /><ASelect
      v-model:value="keys"
      aria-label="唯一键"
      mode="multiple"
      :options="common"
      placeholder="唯一键（可多选）"
    />
  </div>
  <p>仅对比当前已加载的脱敏结果，隐藏值的变化无法识别。不会重新执行查询。</p>
  <p v-if="typeof diff === 'string'">{{ diff }}</p>
  <template v-else>
    <div class="op-line">
      <b v-for="(n, k) in diff.count" :key="k" :data-type="k"
        >{{ k }} {{ n }} 行</b
      >
    </div>
    <table v-if="diff.changes.length">
      <thead>
        <tr>
          <th>变化</th>
          <th>键值</th>
          <th>字段</th>
          <th>左侧</th>
          <th>右侧</th>
        </tr>
      </thead>
      <tbody>
        <tr
          v-for="(d, i) in diff.changes.slice((page - 1) * 50, page * 50)"
          :key="i"
        >
          <td :data-type="d.type">{{ d.type }}</td>
          <td>{{ d.key }}</td>
          <td>{{ d.column }}</td>
          <td>{{ d.before }}</td>
          <td>{{ d.after }}</td>
        </tr>
      </tbody>
    </table>
    <APagination
      v-model:current="page"
      :total="diff.changes.length"
      :page-size="50"
      :show-size-changer="false"
      hide-on-single-page
    />
  </template>
</template>
<style scoped>
.ant-select {
  flex: 1;
  min-width: 0;
}
[data-type="修改"] {
  color: var(--amber);
}
[data-type="新增"] {
  color: var(--green);
}
[data-type="删除"] {
  color: var(--red);
}
td:first-child {
  white-space: nowrap;
}
</style>
