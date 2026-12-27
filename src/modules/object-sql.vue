<script setup lang="ts">
import { computed, ref } from "vue";
import { Modal as AModal, Input as AInput } from "ant-design-vue";
import { type Connection } from "../api/client";
import { mask } from "../api/privacy";
import { copyText } from "../api/clipboard";
import { valid } from "./create-table";
import { useWorkspace } from "../stores/workspace";
const emit = defineEmits<{
  copyFields: [connection: Connection, source: string, target: string];
}>();
const ws = useWorkspace(),
  conn = ref<Connection>(),
  action = ref(""),
  source = ref(""),
  name = ref("");
function show(c: Connection, mode: string, object = "") {
  conn.value = c;
  source.value = object;
  action.value = mode;
  name.value = mode === "复制表结构" ? object.split(".").at(-1) + "_copy" : "";
}
const mysql = computed(() => conn.value?.profile.kind === "mysql");
const sql = computed(() => {
  const c = conn.value;
  if (!c || !valid(name.value)) return "";
  const q = mysql.value ? String.fromCharCode(96) : '"';
  const quote = (s: string) => q + s.replaceAll(q, q + q) + q;
  const target = quote(name.value),
    db = c.profile.database;
  if (action.value === "新建数据库") return "CREATE DATABASE " + target + ";";
  if (action.value === "复制数据库") {
    if (!db || mask(db) !== db || name.value === db) return "";
    if (!mysql.value)
      return "CREATE DATABASE " + target + " TEMPLATE " + quote(db) + ";";
    const tables = ws.catalogs[c.id]?.objects.filter(
      (t) => ws.objectKind(c.id, t) === "table",
    );
    if (
      !tables?.length ||
      tables.some((t) => mask(t) !== t) ||
      ws.catalogs[c.id].truncated
    )
      return "";
    return [
      "CREATE DATABASE " + target + ";",
      ...tables.map(
        (t) =>
          "CREATE TABLE " +
          target +
          "." +
          quote(t) +
          " LIKE " +
          quote(db) +
          "." +
          quote(t) +
          ";",
      ),
    ].join("\n");
  }
  if (action.value === "重命名数据库")
    return mysql.value || !db || mask(db) !== db || name.value === db
      ? ""
      : "ALTER DATABASE " + quote(db) + " RENAME TO " + target + ";";
  const parts = mysql.value ? [db, source.value] : source.value.split(".");
  if (parts.length === 1)
    parts.unshift(c.profile.schema || ws.catalogs[c.id]?.schema || "public");
  if (
    parts.length !== 2 ||
    parts.some((p) => !p || mask(p) !== p) ||
    parts[1] === name.value
  )
    return "";
  const from = parts.map(quote).join("."),
    to = quote(parts[0]) + "." + target;
  if (action.value === "复制表结构")
    return (
      "CREATE TABLE " +
      to +
      (mysql.value ? " LIKE " + from : " (LIKE " + from + " INCLUDING ALL)") +
      ";"
    );
  return (
    "ALTER TABLE " + from + " RENAME TO " + (mysql.value ? to : target) + ";"
  );
});
defineExpose({ show });
</script>
<template>
  <a-modal
    :open="!!conn"
    :title="action + ' · SQL 预览'"
    ok-text="复制 SQL"
    cancel-text="关闭"
    :ok-button-props="{ disabled: !sql }"
    @cancel="conn = undefined"
    @ok="copyText(sql)"
  >
    <p v-if="conn">
      {{ mask(conn.profile.name) }} · {{ mask(conn.profile.database) }}
      {{ mask(source) }}
    </p>
    <label
      >新名称<a-input
        v-model:value="name"
        placeholder="字母、数字或下划线，不能以数字开头"
    /></label>
    <p v-if="action === '复制表结构'">
      不复制数据、外键或触发器。请核对默认值及序列引用。
    </p>
    <p v-if="action === '复制数据库'">
      {{
        mysql
          ? "仅生成已加载的普通表结构，不含数据、外键、触发器和视图。目录缺失或被截断时无法生成。"
          : "将复制库内对象和数据。请从其他数据库执行，先断开源库的连接，核对目标权限和可用空间。"
      }}
    </p>
    <p v-if="action === '重命名数据库'">
      请从其他数据库执行，先断开目标库的连接，并同步修改对应的连接配置。
    </p>
    <p v-if="action === '重命名表'">请先核对视图、应用查询等依赖项。</p>
    <pre v-if="sql">{{ sql }}</pre>
    <p v-else-if="name">请检查名称、字节长度和源对象，目标名称须与原名不同。</p>
    <p>仅生成 SQL，不会自动执行。</p>
    <template v-if="action === '复制表结构' && conn">
      <button
        :disabled="!sql"
        @click="
          emit('copyFields', conn, source, name);
          conn = undefined;
        "
      >
        按字段新建表…
      </button>
      <p>
        可另用建表向导复用普通字段和主键，不复制索引、外键、触发器及数据。需核对定义后单独确认。
      </p></template
    >
  </a-modal>
</template>
<style scoped>
pre {
  max-height: 40vh;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  padding: var(--pad);
  background: var(--wash);
  border-radius: var(--radius);
}
p {
  color: var(--secondary);
  margin: var(--pad) 0;
}
</style>
