<script setup lang="ts">
import { ref } from "vue";
import { ChevronDown, ChevronRight, Folder, FileCode2 } from "lucide-vue-next";
import { Modal as AModal, message } from "ant-design-vue";
import { api } from "../api/client";
import { mask } from "../api/privacy";
import { copyText } from "../api/clipboard";
const props = defineProps<{ id: string; search: string }>();
const branches = ref(
  ["存储过程", "函数", "触发器"].map((label, i) => ({
    label,
    kind: ["PROCEDURE", "FUNCTION", "TRIGGER"][i],
    open: false,
    busy: false,
    more: false,
    rows: [] as string[][],
  })),
);
const ddl = ref(""),
  title = ref(""),
  masked = ref(false);
async function read(b: (typeof branches.value)[number], row?: string[]) {
  if (b.busy) return;
  if (!row && b.open) {
    b.open = false;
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
  <template v-for="b in branches" :key="b.kind">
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
      }}<small>{{ b.busy ? "读取中…" : b.open ? b.rows.length : "" }}</small>
    </button>
    <div v-if="b.open" class="objects">
      <button
        v-for="row in b.rows.filter((r) =>
          r[1].toLowerCase().includes(search.trim().toLowerCase()),
        )"
        :key="row[0]"
        :title="mask(row[1])"
        @click="read(b, row)"
      >
        <FileCode2 /><span>{{ mask(row[1]) }}</span>
      </button>
      <p v-if="!b.rows.length">暂无可见{{ b.label }}</p>
      <p v-if="b.more">仅显示前 5000 项</p>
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
