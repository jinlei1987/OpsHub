<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api } from "../api/client";
import {
  InputPassword as AInputPassword,
  message,
  Modal as AModal,
  Textarea as ATextarea,
} from "ant-design-vue";
import { useWorkspace } from "../stores/workspace";
import { mask, isSensitiveName } from "../api/privacy";
import JsonTree from "../components/JsonTree.vue";
const ws = useWorkspace(),
  password = ref(""),
  busy = ref(false),
  key = ref(""),
  origin = ref(""),
  mode = ref(""),
  draft = ref(""),
  before = ref(""),
  identity = ref(""),
  review = ref(false),
  err = ref(""),
  tree = ref(true);
const collection = computed(
  () => ws.tab?.executed?.trim().split("\n")[0] || "",
);
const projected = computed(
  () => Object.keys(ws.tab?.mongo?.projection || {}).length > 0,
);
const blocked = computed(
  () =>
    projected.value ||
    !identity.value ||
    !key.value ||
    [before.value, identity.value].some(
      (v) => v.includes("****") || mask(v) !== v || isSensitiveName(v),
    ),
);
const original = computed(() => {
  try {
    return JSON.parse(before.value);
  } catch {
    return null;
  }
});
const changes = ref<string[]>([]);
function close() {
  mode.value = draft.value = before.value = identity.value = err.value = "";
  password.value = key.value = "";
  origin.value = ws.tab?.id ?? "";
  changes.value = [];
  review.value = false;
  tree.value = true;
}
watch(() => [ws.active, ws.tab?.result], close);
function show(id: string, text: string, index: number) {
  close();
  key.value = ws.tab?.result?.mongoIds?.[index] ?? "";
  identity.value = id;
  before.value = text;
  mode.value = "查看文档";
  draft.value = original.value ? JSON.stringify(original.value, null, 2) : text;
}
async function preview() {
  if (busy.value) return;
  if (review.value) {
    const tab = ws.tab;
    if (!tab || tab.id !== origin.value || !password.value) return;
    busy.value = true;
    try {
      await api("mongo_update", {
        id: tab.id,
        password: password.value,
        change: {
          collection: collection.value,
          identity: key.value,
          before: before.value,
          after: mode.value === "删除文档" ? "" : draft.value,
          operation:
            mode.value === "删除文档"
              ? "delete"
              : mode.value === "编辑文档"
                ? "replace"
                : "insert",
        },
      });
      message.success("文档已更新，回收副本保留 7 天");
      ws.invalidate(tab.id);
      if (ws.tab === tab) {
        close();
        await ws.refresh();
      }
    } catch (e) {
      err.value = mask(String(e));
    } finally {
      password.value = "";
      busy.value = false;
    }
    return;
  }
  if (mode.value === "查看文档") {
    close();
    return;
  }
  err.value = "";
  if (mode.value === "删除文档") {
    review.value = true;
    return;
  }
  try {
    const obj = JSON.parse(draft.value);
    if (
      !obj ||
      typeof obj !== "object" ||
      Array.isArray(obj) ||
      Object.hasOwn(obj, "_id")
    )
      throw Error();
    if (
      isSensitiveName(JSON.stringify(obj)) ||
      mask(draft.value) !== draft.value ||
      draft.value.includes("****")
    ) {
      err.value = "内容可能包含敏感信息或脱敏标记";
      return;
    }
    const old = original.value || {};
    changes.value = [...new Set([...Object.keys(old), ...Object.keys(obj)])]
      .filter((k) => JSON.stringify(old[k]) !== JSON.stringify(obj[k]))
      .map(
        (k) =>
          (!Object.hasOwn(obj, k)
            ? "移除 "
            : !Object.hasOwn(old, k)
              ? "新增 "
              : "修改 ") + k,
      );
    if (!changes.value.length) {
      err.value = "未发现字段变动";
      return;
    }
    review.value = true;
  } catch {
    err.value = "请输入 JSON 对象，_id 由系统单独处理";
  }
}
defineExpose({ show });
</script>
<template>
  <button
    :disabled="!collection || !!ws.tab?.running"
    @click="
      close();
      mode = '新增文档';
      draft = '{}';
    "
  >
    新增文档
  </button>
  <a-modal
    :open="!!mode"
    :title="mode"
    :confirm-loading="busy"
    :ok-button-props="{ disabled: review && !password }"
    :mask-closable="false"
    :closable="!busy"
    :keyboard="!busy"
    :cancel-button-props="{ disabled: busy }"
    :ok-text="
      review ? '验证密码并提交' : mode === '查看文档' ? '完成' : '预览差异'
    "
    :cancel-text="review ? '返回修改' : '取消'"
    @ok="preview"
    @cancel="
      password = '';
      review ? (review = false) : close();
    "
  >
    <p>
      {{ mask(ws.current.profile.name) }} /
      {{ mask(ws.current.profile.database) }} / {{ mask(collection) }}
      <span v-if="identity"> · _id {{ mask(identity) }}</span>
    </p>
    <template v-if="mode === '查看文档'">
      <button v-if="original" @click="tree = !tree">
        {{ tree ? "查看 JSON" : "查看树形结构" }}
      </button>
      <button :disabled="blocked || !original" @click="mode = '编辑文档'">
        编辑文档
      </button>
      <button
        class="failure"
        :disabled="blocked || !original"
        @click="mode = '删除文档'"
      >
        删除文档
      </button>
      <p v-if="blocked">投影、缺少标识或已脱敏的文档仅可查看。</p>
      <div v-if="tree && original" class="detail">
        <JsonTree :value="original" label="文档" :depth="0" />
      </div>
      <pre v-else class="detail">{{ draft }}</pre>
    </template>
    <template v-else-if="review"
      ><p>
        {{
          changes.join(" · ") || "删除这条文档"
        }}。提交前加密备份。恢复新增文档会移除该文档。
      </p>
      <a-input-password
        v-model:value="password"
        placeholder="当前连接密码"
        autocomplete="new-password"
      />
      <pre class="detail">{{ draft }}</pre>
    </template>
    <pre class="detail" v-else-if="mode === '删除文档'">{{ draft }}</pre>
    <a-textarea
      v-else
      v-model:value="draft"
      aria-label="文档 JSON"
      :rows="12"
    />
    <p role="alert" v-if="err">{{ err }}</p>
  </a-modal>
</template>
<style scoped>
.detail {
  max-height: 45vh;
  overflow: auto;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
  background: var(--wash);
  padding: var(--pad);
  border-radius: var(--radius);
}
button {
  margin-right: var(--gap);
  color: var(--accent);
}
.failure,
[role="alert"] {
  color: var(--red);
}
</style>
