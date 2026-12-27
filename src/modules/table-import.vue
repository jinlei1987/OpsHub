<script setup lang="ts">
import { computed, ref, watch, onBeforeUnmount } from "vue";
import { Modal as AModal, Select as ASelect } from "ant-design-vue";
import { mask, displayResult, isSensitiveName } from "../api/privacy";
import { parseTsv } from "../api/sql";
import { api, type Result, type Field } from "../api/client";
const props = defineProps<{
  fields: Field[];
  target: string;
  id: string;
  object: string;
  all: Field[];
}>();
const emit = defineEmits<{
  close: [];
  accept: [Map<string, string | null>[], Update[]?];
}>();
const headers = ref<string[]>([]),
  rows = ref<(string | null)[][]>([]),
  mapping = ref<(string | undefined)[]>([]),
  error = ref(""),
  busy = ref(false);
async function choose(e: Event) {
  const input = e.target as HTMLInputElement,
    file = input.files?.[0];
  if (!file) return;
  input.value = "";
  busy.value = true;
  rows.value = [];
  skip.value = false;
  headers.value = [];
  error.value = "";
  try {
    if (file.size > (/\.xlsx$/i.test(file.name) ? 2_000_000 : 16_000_000))
      throw Error("文件过大，CSV 和 JSON 限 16 MB，XLSX 限 2 MB");
    let names: string[], data: (string | null)[][];
    if (/\.json$/i.test(file.name)) {
      const parsed = JSON.parse(await file.text()) as Record<string, unknown>[];
      if (
        !Array.isArray(parsed) ||
        !parsed.length ||
        parsed.length > 10000 ||
        parsed.some((x) => !x || typeof x !== "object" || Array.isArray(x))
      )
        throw Error("请使用 1 至 10000 行的 JSON 对象数组");
      names = Object.keys(parsed[0]);
      data = parsed.map((obj, i) => {
        if (
          Object.keys(obj).length !== names.length ||
          names.some((k) => !Object.hasOwn(obj, k))
        )
          throw Error("数据第 " + (i + 1) + " 行的字段与首行不一致");
        return names.map((k) => {
          const v = obj[k];
          if (v === null) return null;
          if (
            typeof v === "object" ||
            (typeof v === "number" &&
              (!Number.isFinite(v) || Math.abs(v) > Number.MAX_SAFE_INTEGER))
          )
            throw Error(
              "数据第 " + (i + 1) + " 行含嵌套结构或超大数值，请用字符串",
            );
          return String(v);
        });
      });
    } else if (/\.xlsx$/i.test(file.name)) {
      const read = (await import("read-excel-file")).default;
      const [first, ...rest] = await read(file, {
        trim: false,
        parseNumber: (s) => s,
      });
      names = (first ?? []).map((v) => String(v ?? ""));
      data = rest.map((r) =>
        Array.from(r, (v) =>
          v == null
            ? null
            : v instanceof Date
              ? v.toISOString().slice(0, 19).replace("T", " ")
              : String(v),
        ),
      );
    } else if (/\.csv$/i.test(file.name)) {
      const [first, ...rest] = parseTsv(
        new TextDecoder("utf-8", { fatal: true }).decode(
          await file.arrayBuffer(),
        ),
        true,
      );
      names = first;
      data = rest.map((r) =>
        r.map((v) =>
          v === "\\N" ? null : v.startsWith("\\\\") ? v.slice(1) : v,
        ),
      );
    } else throw Error("请选择 CSV、XLSX 或 JSON");
    if (
      !data.length ||
      data.length > 10000 ||
      !names.length ||
      names.length > 100
    )
      throw Error("请提供 1 至 10000 行数据，最多 100 列");
    if (names.some((n) => !n.trim()) || new Set(names).size !== names.length)
      throw Error("表头不能为空或重复");
    const bad = data.findIndex((r) => r.length !== names.length);
    if (bad >= 0) throw Error("数据第 " + (bad + 1) + " 行的列数与表头不一致");
    headers.value = names;
    rows.value = data;
    mapping.value = names.map(
      (n) => props.fields.find((f) => f.name === n)?.name,
    );
  } catch (e) {
    error.value =
      e instanceof Error && /^[\u4e00-\u9fff]/.test(e.message)
        ? e.message
        : "无法读取文件，请检查格式和编码";
  } finally {
    busy.value = false;
  }
}
const options = computed(() =>
  props.fields.map((f) => ({ value: f.name, label: f.name + " · " + f.type })),
);
const skip = ref(false);
function downloadErrors() {
  const blob = new Blob(
    ["\ufeff数据行,问题\r\n" + (checked.value.issues || []).join("\r\n")],
    { type: "text/csv" },
  );
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = "import-errors.csv";
  link.click();
  URL.revokeObjectURL(link.href);
}
const checked = computed(() => {
  const keys = mapping.value.filter(Boolean);
  if (!keys.length) return { error: "请至少映射一个字段" };
  if (new Set(keys).size !== keys.length) return { error: "目标字段不能重复" };
  const records: Map<string, string | null>[] = [];
  const seen = new Set<string>(),
    issues: string[] = [];
  const primary = props.fields.filter((f) => f.primary).map((f) => f.name);
  rowLoop: for (const [i, row] of rows.value.entries()) {
    const record = new Map<string, string | null>();
    for (const [j, name] of mapping.value.entries()) {
      if (!name) continue;
      const f = props.fields.find((f) => f.name === name)!,
        v = row[j];
      if (
        isSensitiveName(headers.value[j]) ||
        (v === null
          ? !f.nullable
          : v.includes("****") ||
            displayResult({ columns: [name], rows: [[v]] }).rows[0][0] !== v ||
            (/^(integer|smallint|bigint|int|tinyint|mediumint)$/i.test(
              f.base,
            ) &&
              !/^[-+]?\d+$/.test(v)) ||
            (/^(decimal|numeric)$/i.test(f.base) &&
              !/^[-+]?\d+(?:\.\d+)?$/.test(v)))
      ) {
        issues.push(i + 1 + ",第" + (j + 1) + "列值无效、敏感或不允许为空");
        continue rowLoop;
      }
      record.set(name, v);
    }
    if (primary.length && primary.every((k) => record.get(k) != null)) {
      const id = JSON.stringify(primary.map((k) => record.get(k)));
      if (seen.has(id)) {
        issues.push(i + 1 + ",文件内主键重复");
        continue;
      }
      seen.add(id);
    }
    records.push(record);
  }
  if (issues.length && (!skip.value || !records.length))
    return { issues, error: "数据第 " + issues[0].replace(",", " 行 · ") };
  return { records, issues };
});
type Update = {
  values: (string | null)[];
  original: (string | null)[];
  version: string;
  keys: Record<string, string>;
};
const policy = ref("stop"),
  plan = ref<{
    inserts: Map<string, string | null>[];
    updates: Update[];
    hits: number;
  }>();
const keys = computed(() =>
  props.all.filter((f) => f.primary).map((f) => f.name),
);
const keyed = computed(
  () =>
    keys.value.length > 0 && keys.value.every((k) => mapping.value.includes(k)),
);
watch([checked, policy], () => {
  plan.value = undefined;
  error.value = "";
});
let disposed = false;
onBeforeUnmount(() => (disposed = true));
async function inspect() {
  const records = checked.value.records;
  if (!records || busy.value) return;
  if (!keyed.value) return emit("accept", records);
  if (plan.value) return emit("accept", plan.value.inserts, plan.value.updates);
  busy.value = true;
  error.value = "";
  const mode = policy.value;
  try {
    const inserts: typeof records = [],
      updates: Update[] = [],
      seen = new Set<string>();
    let hits = 0;
    for (let start = 0; start < records.length; start += 100) {
      const chunk = records.slice(start, start + 100);
      const keyRows = chunk.map((row) =>
        Object.fromEntries(keys.value.map((k) => [k, row.get(k)])),
      );
      const raw = await api<Result & { indices: number[] }>("execute", {
        id: props.id,
        action: "import_check",
        text: JSON.stringify({ object: props.object, keys: keyRows }),
        requestId: crypto.randomUUID(),
      });
      if (
        disposed ||
        records !== checked.value.records ||
        policy.value !== mode
      )
        return;
      if (
        !raw.indices ||
        !raw.versions ||
        raw.columns.join("\0") !== props.all.map((f) => f.name).join("\0")
      )
        throw Error("表结构已变化，请刷新");
      const data = displayResult(raw);
      for (const [i, row] of chunk.entries()) {
        const at = raw.indices.indexOf(i);
        if (at < 0) {
          inserts.push(row);
          continue;
        }
        hits++;
        if (mode !== "update") continue;
        const original = data.rows[at],
          values = [...original],
          keys: Record<string, string> = Object.create(null);
        props.all.forEach((f, j) => {
          if (f.primary) {
            const v = original[j];
            if (v == null || v.includes("****")) throw Error("无法核对主键");
            keys[f.name] = v;
            return;
          }
          if (!row.has(f.name) || row.get(f.name) === original[j]) return;
          if (!f.editable || original[j]?.includes("****"))
            throw Error("第 " + (start + i + 1) + " 行涉及只读或脱敏字段");
          values[j] = row.get(f.name)!;
        });
        const key = JSON.stringify(keys);
        if (seen.has(key)) throw Error("多行匹配同一记录，请先去重");
        seen.add(key);
        if (values.some((v, j) => original[j] !== v))
          updates.push({ values, original, keys, version: raw.versions[at] });
      }
    }
    plan.value = { inserts, updates, hits };
  } catch (e) {
    error.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <a-modal
    open
    title="导入表数据"
    :ok-text="!keyed ? '检查新增草稿' : plan ? '检查导入草稿' : '检查主键冲突'"
    :confirm-loading="busy"
    cancel-text="取消"
    :ok-button-props="{
      disabled:
        !checked.records ||
        (!!plan &&
          ((policy === 'stop' && !!plan.hits) ||
            !(plan.inserts.length + plan.updates.length))),
    }"
    @cancel="emit('close')"
    @ok="inspect"
  >
    <section class="import">
      <b>{{ mask(target) }}</b>
      <span
        >UTF-8 CSV、XLSX 首张工作表或 JSON 对象数组。最多 1 万行，分批确认，CSV
        用 \N 表示 NULL。</span
      >
      <input
        type="file"
        accept=".csv,.xlsx,.json"
        :disabled="busy"
        @change="choose"
      />
      <template v-if="rows.length"
        ><b>{{ rows.length }} 行 · 未映射的字段使用数据库默认值</b>
        <div class="mapping">
          <template v-for="(name, i) in headers" :key="i"
            ><span>{{ mask(name) }}</span
            ><a-select
              v-model:value="mapping[i]"
              :disabled="isSensitiveName(name)"
              allow-clear
              placeholder="跳过此列"
              :options="options"
          /></template>
        </div>
      </template>
      <label v-if="keyed"
        ><span v-if="all.some((f) => f.primary && f.generated)"
          >自增或生成的主键仅用于匹配，新增时由数据库分配。</span
        >目标主键重复时
        <a-select
          v-model:value="policy"
          :disabled="busy"
          :options="[
            { label: '停止导入', value: 'stop' },
            { label: '跳过已有行', value: 'skip' },
            { label: '更新映射字段', value: 'update' },
          ]"
      /></label>
      <p v-if="plan">
        预计新增 {{ plan.inserts.length }} 行 · 修改
        {{ plan.updates.length }} 行 · 主键命中 {{ plan.hits }} 行。{{
          policy === "stop" && plan.hits
            ? "发现重复，已停止。"
            : "更新和新增分批独立确认，取消不会撤销已提交批次。"
        }}
      </p>
      <div v-if="checked.issues?.length">
        <button @click="downloadErrors">
          下载 {{ checked.issues.length }} 条错误
        </button>
        <label
          ><input
            type="checkbox"
            v-model="skip"
          />跳过错误及重复主键行，保留首条有效记录</label
        >
      </div>
      <div role="alert">
        {{ busy ? "正在解析…" : error || (rows.length ? checked.error : "") }}
      </div>
    </section></a-modal
  >
</template>
<style scoped>
.import,
.mapping {
  display: grid;
  gap: var(--pad);
  overflow-wrap: anywhere;
}
.mapping {
  grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);
  align-items: center;
  max-height: 40vh;
  overflow: auto;
}
.import [role="alert"] {
  color: var(--red);
}
</style>
