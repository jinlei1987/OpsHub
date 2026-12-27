<script setup lang="ts">
import { ref, computed, watch, onBeforeUnmount } from "vue";
import { Select as ASelect, message } from "ant-design-vue";
import { api, exportCsv, type Connection } from "../api/client";
import { safeDraft, mask } from "../api/privacy";
import TableGrants from "./table-grants.vue";
const props = defineProps<{ db: Connection; permissions: boolean }>();
const fields = ref<string[][]>([]),
  edges = ref<string[][]>([]),
  selected = ref(""),
  busy = ref(false),
  error = ref(""),
  partial = ref(false);
const key = (row: string[], start = 0) =>
  JSON.stringify(row.slice(start, start + 2));
const objects = computed(() => {
  const all = new Map<string, string[]>();
  for (const f of fields.value)
    if (!props.permissions || f[2] === "BASE TABLE") all.set(key(f), f);
  return all;
});
const table = computed(() => objects.value.get(selected.value));
const rows = computed(() =>
  fields.value.filter((f) => key(f) === selected.value),
);
const linked = computed(() =>
  edges.value.filter(
    (r) => key(r) === selected.value || key(r, 3) === selected.value,
  ),
);
let generation = 0;
async function load() {
  const token = ++generation,
    id = props.db.id;
  selected.value = "";
  fields.value = [];
  edges.value = [];
  error.value = "";
  busy.value = true;
  const read = (action: string) =>
    api<{ rows: string[][]; more: boolean }>("execute", {
      id,
      action,
      text: "",
      requestId: crypto.randomUUID(),
    });
  try {
    const data = await read("directory");
    if (token !== generation) return;
    fields.value = data.rows.map((r) =>
      r.map((s, i) =>
        [3, 7].includes(i) && !safeDraft(s) ? "******" : mask(s),
      ),
    );
    partial.value = data.more;
    selected.value = objects.value.keys().next().value || "";
    if (!props.permissions) {
      const graph = await read("relations");
      if (token !== generation) return;
      edges.value = graph.rows.map((row) => row.map(mask));
      partial.value ||= graph.more;
    }
  } catch (e) {
    if (token === generation) error.value = mask(String(e));
  } finally {
    if (token === generation) busy.value = false;
  }
}
watch(() => [props.db.id, props.permissions], load, { immediate: true });
onBeforeUnmount(() => generation++);
async function save(items: string[][]) {
  try {
    await exportCsv({
      columns: [
        "数据库",
        "模式",
        "对象",
        "类别",
        "表注释",
        "字段",
        "类型",
        "可空",
        "字段注释",
      ],
      rows: items.map((f) => [mask(props.db.profile.database), ...f]),
    });
  } catch (e) {
    message.error(mask(String(e)));
  }
}
</script>
<template>
  <p v-if="busy">读取可见元数据…</p>
  <p v-if="error" role="alert">{{ error }}</p>
  <p v-if="partial">元数据超出上限，仅展示部分结果，已停用导出。</p>
  <div class="op-line">
    <ASelect
      class="op-grow"
      v-model:value="selected"
      show-search
      option-filter-prop="label"
      placeholder="选择表"
      :options="
        [...objects].map(([value, r]) => ({ value, label: r[0] + '.' + r[1] }))
      "
    />
    <template v-if="!permissions"
      ><button :disabled="busy || partial || !table" @click="save(rows)">
        导出当前表</button
      ><button
        :disabled="busy || partial || !fields.length"
        @click="save(fields)"
      >
        导出全库字典
      </button></template
    >
  </div>
  <template v-if="table">
    <TableGrants
      v-if="permissions && !selected.includes('*')"
      :db="db"
      :schema="table[0]"
      :table="table[1]"
    />
    <template v-else-if="!permissions">
      <h3>ER 图 · {{ table[1] }}</h3>
      <p v-if="!linked.length">未读取到此表的可见外键。只展示声明的关联。</p>
      <div v-for="r in linked" :key="JSON.stringify(r)" class="edge">
        <button
          :class="{ focus: key(r) === selected }"
          :disabled="!objects.has(key(r))"
          @click="selected = key(r)"
        >
          <b>{{ r[0] }}.{{ r[1] }}</b
          ><code>{{ r[2] }}</code>
        </button>
        <span>{{ r[6] }}<strong>外键 ─────→ 引用</strong></span>
        <button
          :class="{ focus: key(r, 3) === selected }"
          :disabled="!objects.has(key(r, 3))"
          @click="selected = key(r, 3)"
        >
          <b>{{ r[3] }}.{{ r[4] }}</b
          ><code>{{ r[5] }}</code>
        </button>
      </div>
      <h3>数据字典 · {{ table[1] }} {{ table[3] }}</h3>
      <table>
        <thead>
          <tr>
            <th>字段</th>
            <th>类型</th>
            <th>允许空</th>
            <th>注释</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in rows" :key="r[4]">
            <td>{{ r[4] }}</td>
            <td>{{ r[5] }}</td>
            <td>{{ r[6] === "YES" ? "是" : "否" }}</td>
            <td>{{ r[7] }}</td>
          </tr>
        </tbody>
      </table>
    </template></template
  >
</template>
<style scoped>
.edge {
  display: grid;
  grid-template-columns: 1fr 1fr 1fr;
  align-items: center;
  text-align: center;
  margin-block: var(--gap);
  gap: var(--gap);
  overflow-wrap: anywhere;
}
.edge button {
  display: grid;
  background: var(--wash);
  border: 1px solid var(--line);
  height: auto;
  white-space: normal;
  padding: var(--pad);
}
.edge strong {
  display: block;
  color: var(--secondary);
}
.edge .focus {
  background: var(--tint);
  border-color: var(--accent);
  color: var(--accent);
}
h3 {
  margin-block: var(--lg);
}
</style>
