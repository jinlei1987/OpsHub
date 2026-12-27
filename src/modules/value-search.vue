<script setup lang="ts">
import { ref, onBeforeUnmount, computed, watch } from "vue";
import { api, type Result, type Connection } from "../api/client";
import {
  displayResult,
  mask,
  isSensitiveName,
  safeDraft,
} from "../api/privacy";
import { Input as AInput, Select as ASelect } from "ant-design-vue";
const props = defineProps<{
  db: Connection;
  source?: string;
  field?: string;
}>();
const emit = defineEmits<{ pick: [value: string] }>();
type Target = { object: string; cols: string[]; key?: string };
const tables = ref<Target[]>([]),
  selected = ref<string[]>([]),
  term = ref(""),
  busy = ref(""),
  note = ref(""),
  progress = ref(""),
  failed = ref<string[]>([]);
const hits = ref<{ table: Target; data: Result }[]>([]);
let generation = 0;
function stop() {
  generation++;
  if (busy.value) void api("cancel", { requestId: busy.value }).catch(() => {});
  busy.value = "";
}
onBeforeUnmount(stop);
watch(
  () => props.db.id,
  () => {
    stop();
    tables.value = [];
    selected.value = [];
    hits.value = [];
    term.value = "";
    note.value = "";
  },
);
const pg = computed(() => props.db.profile.kind === "postgres");
const name = (s: string, t: string) => (pg.value ? s + "." + t : t);
async function read(action: string, text = "") {
  const requestId = (busy.value = crypto.randomUUID());
  const v = await api<Result>("execute", {
    id: props.db.id,
    action,
    text,
    requestId,
  });
  if (busy.value !== requestId) throw Error("已停止");
  return v;
}
async function load() {
  stop();
  const k = generation;
  note.value = "";
  tables.value = [];
  selected.value = [];
  hits.value = [];
  failed.value = [];
  progress.value = "";
  try {
    const source = props.source?.split("."),
      schema =
        source?.length === 2
          ? source[0]
          : pg.value
            ? props.db.profile.schema || "public"
            : props.db.profile.database;
    if (source) {
      const rel = await read("relations");
      if (rel.more) throw Error("外键目录不完整");
      const edges = rel.rows as string[][];
      tables.value = edges
        .filter(
          (e) =>
            e[0] === schema &&
            e[1] === source.at(-1) &&
            e[2] === props.field &&
            e[3] === schema &&
            edges.filter(
              (x) => x[0] === schema && x[1] === e[1] && x[6] === e[6],
            ).length === 1 &&
            !isSensitiveName(e[5]) &&
            !e[4].includes("."),
        )
        .map((e) => ({ object: name(schema, e[4]), key: e[5], cols: [] }));
      if (!tables.value.length)
        throw Error("此字段没有同模式下可单独回填的外键");
      if (tables.value.length > 1)
        throw Error("该字段关联多个约束，请核对后手动填写");
      selected.value = [tables.value[0].object];
      await search();
    } else {
      const d = await read("directory"),
        group = new Map<string, Target>();
      for (const row of d.rows as string[][]) {
        const [s, t, kind, , col, type] = row;
        if (
          !col ||
          kind === "VIEW" ||
          isSensitiveName(col) ||
          !safeDraft(col) ||
          [s, t].some((v) => !v || v.includes(".") || !safeDraft(v)) ||
          !/char|text|int|numeric|decimal|uuid|serial/i.test(type)
        )
          continue;
        const object = name(s, t);
        if (!group.has(object)) group.set(object, { object, cols: [] });
        group.get(object)!.cols.push(col);
      }
      tables.value = [...group.values()];
      if (d.more) note.value = "目录已截断，仅可搜索列出的表";
    }
  } catch (e) {
    if (k === generation) note.value = mask(String(e));
  } finally {
    if (k === generation) busy.value = "";
  }
}
async function search() {
  stop();
  const k = generation,
    q = term.value.trim();
  hits.value = [];
  failed.value = [];
  note.value = "";
  progress.value = "";
  const targets = tables.value.filter((t) => selected.value.includes(t.object));
  if (
    !targets.length ||
    (!q && !props.field) ||
    targets.length > 32 ||
    !safeDraft(q || "a")
  ) {
    note.value = "请选择 1 至 32 张表，输入非敏感搜索词";
    return;
  }
  try {
    let done = 0;
    for (const t of targets) {
      if (k !== generation) return;
      progress.value = ++done + " / " + targets.length;
      try {
        let cols = t.cols;
        if (t.key && !cols.length) {
          const sample = displayResult(
            await read(
              "browse",
              JSON.stringify({ object: t.object, page: 1, size: 20 }),
            ),
          );
          t.cols = cols = sample.columns.filter((c) => !isSensitiveName(c));
          if (!q) {
            hits.value.push({ table: t, data: sample });
            continue;
          }
        }
        const seen = new Set<string>();
        for (let i = 0; i < cols.length; i += 16) {
          if (k !== generation) return;
          const filters = q
            ? cols
                .slice(i, i + 16)
                .map((col) => ({ col, op: "contains", value: q }))
            : [];
          const v = displayResult(
            await read(
              "browse",
              JSON.stringify({
                object: t.object,
                page: 1,
                size: 20,
                filters,
                any: true,
              }),
            ),
          );
          if (k !== generation) return;
          v.rows = v.rows.filter((row) => {
            const id = JSON.stringify(row);
            if (seen.has(id) || seen.size >= 20) return false;
            seen.add(id);
            return true;
          });
          if (v.rows.length) hits.value.push({ table: t, data: v });
          if (!q || seen.size >= 20) break;
        }
      } catch {
        if (k === generation) failed.value.push(t.object);
      }
    }
  } finally {
    if (k === generation) busy.value = "";
  }
}
function pick(v: string | null) {
  if (v != null && !v.includes("*") && safeDraft(v)) emit("pick", v);
}
if (props.source) void load();
</script>
<template>
  <div class="search-panel">
    <div class="op-line">
      <button v-if="!source" @click="load" :disabled="!!busy">
        读取表目录
      </button>
      <span v-if="source && tables.length === 1">{{
        mask(tables[0].object)
      }}</span><ASelect
        v-if="!source && tables.length"
        mode="multiple"
        v-model:value="selected"
        :options="
          tables.map((t) => ({ value: t.object, label: mask(t.object) }))
        "
        placeholder="选择要搜索的表"
        :disabled="!!busy"
        class="spacer"
        :max-tag-count="2"
      />
      <AInput
        v-model:value="term"
        placeholder="搜索字段内容"
        allow-clear
        @press-enter="!busy && search()"
        :disabled="!!busy"
      />
      <button v-if="busy" @click="stop">停止</button
      ><button v-else @click="search" :disabled="!selected.length">
        搜索内容
      </button>
    </div>
    <small
      >{{ progress }} 每表最多展示 20 条不同结果，模糊搜索可能较慢。{{ note }}
      {{ failed.length ? "未完成 " + failed.map(mask).join("、") : "" }}</small
    >
    <div v-if="!busy && progress && !hits.length">未找到可展示的记录</div>
    <div v-for="({ table: t, data }, n) in hits" :key="n">
      <b>{{ mask(t.object) }}</b>
      <table>
        <thead>
          <tr>
            <th v-if="field">选择</th>
            <th v-for="col in data.columns" :key="col">{{ mask(col) }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, i) in data.rows" :key="i">
            <td v-if="t.key">
              <button
                :disabled="
                  !row[data.columns.indexOf(t.key)] ||
                  row[data.columns.indexOf(t.key)]?.includes('*')
                "
                @click="pick(row[data.columns.indexOf(t.key)])"
              >
                填入 {{ t.key }}
              </button>
            </td>
            <td v-for="(v, j) in row" :key="j">
              {{ v === null ? "NULL" : v.slice(0, 160) }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
<style scoped>
.search-panel {
  overflow: auto;
  max-height: 55vh;
  display: grid;
  gap: var(--pad);
}
.search-panel > div {
  overflow: auto;
}
.search-panel .ant-input-affix-wrapper {
  max-width: 40%;
}
td,
th {
  white-space: nowrap;
  padding: var(--pad);
  text-align: left;
  border-bottom: 1px solid var(--line);
}
</style>
