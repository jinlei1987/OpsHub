<script setup lang="ts">
import { computed, ref } from "vue";
import { ChevronDown, ChevronRight, Folder, FileCode2 } from "lucide-vue-next";
import { Modal as AModal, message } from "ant-design-vue";
import { api } from "../api/client";
import { mask } from "../api/privacy";
import { copyText } from "../api/clipboard";
const props = defineProps<{
  id: string;
  search: string;
  oracleObjects?: Record<string, string[]>;
}>();
const labels: Record<string, string> = {
  PROCEDURE: "存储过程",
  FUNCTION: "函数",
  PACKAGE: "包",
  "PACKAGE BODY": "包体",
  TRIGGER: "触发器",
  SEQUENCE: "序列",
  INDEX: "索引",
  SYNONYM: "同义词",
  "MATERIALIZED VIEW": "物化视图",
  TYPE: "类型",
  "TYPE BODY": "类型体",
};
const branches = ref(
  (props.oracleObjects
    ? Object.keys(labels).filter((kind) => props.oracleObjects?.[kind])
    : ["PROCEDURE", "FUNCTION", "TRIGGER"]
  ).map((kind) => ({
    label: labels[kind] ?? kind,
    kind,
    open: false,
    busy: false,
    more: false,
    rows: [] as string[][],
  })),
);
const visible = computed(() => {
  const term = props.search.trim().toLowerCase();
  return branches.value.flatMap((b) => {
    const names = props.oracleObjects?.[b.kind];
    const rows = names
      ? names
          .slice(0, 5000)
          .filter((name) => name.toLowerCase().includes(term))
          .map((name) => [name, name])
      : b.rows.filter((row) => row[1].toLowerCase().includes(term));
    if (names && term && !rows.length) return [];
    return [{ b, rows, more: names ? names.length > 5000 : b.more }];
  });
});
const ddl = ref(""),
  title = ref(""),
  masked = ref(false);
async function read(b: (typeof branches.value)[number], row?: string[]) {
  if (b.busy) return;
  if (!row && (props.oracleObjects || b.open)) {
    b.open = !b.open;
    return;
  }
  b.busy = true;
  try {
    const out = await api<{ rows: string[][]; more: boolean; ddl: string }>(
      "execute",
      {
        id: props.id,
        requestId: crypto.randomUUID(),
        action: "programs",
        text: JSON.stringify({ kind: b.kind, id: row?.[0] }),
      },
    );
    if (row) {
      title.value = mask(row[1]);
      ddl.value = mask(out.ddl);
      masked.value = ddl.value !== out.ddl;
    } else {
      b.rows = out.rows;
      b.more = out.more;
      b.open = true;
    }
  } catch (e) {
    message.error(mask(String(e)));
  } finally {
    b.busy = false;
  }
}
</script>
<template>
  <template v-for="{ b, rows, more } in visible" :key="b.kind">
    <button
      class="branch"
      :aria-expanded="b.open"
      :disabled="b.busy"
      @click="read(b)"
    >
      <component
        class="arrow"
        :is="b.open ? ChevronDown : ChevronRight"
      /><Folder />{{ b.label
      }}<small>{{
        b.busy
          ? "读取中…"
          : oracleObjects || b.open
            ? rows.length + (more ? "+" : "")
            : ""
      }}</small>
    </button>
    <div v-if="b.open" class="objects">
      <button
        v-for="row in rows"
        :key="row[0]"
        :title="mask(row[1])"
        @click="read(b, row)"
      >
        <FileCode2 /><span>{{ mask(row[1]) }}</span>
      </button>
      <p v-if="!rows.length">暂无可见{{ b.label }}</p>
      <p v-if="more">仅显示前 5000 项</p>
    </div></template
  >
  <a-modal
    :open="!!ddl"
    :title="title"
    :width="820"
    :footer="null"
    @cancel="ddl = ''"
  >
    <pre class="program-body">{{ ddl }}</pre>
    <button :disabled="masked" @click="copyText(ddl)">
      {{ masked ? "内容已脱敏" : "复制 DDL" }}
    </button></a-modal
  >
</template>
<style scoped>
.program-body {
  max-height: 60vh;
  overflow: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
