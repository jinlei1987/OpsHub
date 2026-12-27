<script setup lang="ts">
import { ref, computed, watch } from "vue";
import { Modal as AModal, Input as AInput, message } from "ant-design-vue";
import { useWorkspace } from "../stores/workspace";
import { api } from "../api/client";
import { mask } from "../api/privacy";
const ws = useWorkspace(),
  actions = {
    redis_create: "新建 Key",
    redis_copy: "复制 Key",
    redis_rename: "重命名 Key",
    redis_expire: "设置 TTL",
  };
type Action = keyof typeof actions;
const blank = () => ({
  source: "",
  destination: "",
  value: "",
  member: "",
  kind: "string",
  ttl: 3600,
});
const action = ref<Action>("redis_create"),
  draft = ref(blank()),
  open = ref(false),
  busy = ref(false),
  error = ref("");
const plan = ref<{ kind: string; expires: string; revision: string }>();
const create = computed(() => action.value === "redis_create");
let epoch = 0;
watch(
  () => ws.active,
  () => {
    open.value = false;
    epoch++;
    draft.value = blank();
    plan.value = undefined;
  },
);
function show(source = "") {
  epoch++;
  busy.value = false;
  open.value = true;
  plan.value = undefined;
  error.value = "";
  draft.value = { ...blank(), source };
  action.value = source ? "redis_copy" : "redis_create";
}
async function submit() {
  if (busy.value) return;
  const n = epoch,
    prev = plan.value;
  busy.value = true;
  error.value = "";
  try {
    const op = action.value;
    const out = await api<NonNullable<typeof plan.value>>("database_admin", {
      id: ws.current.id,
      action: prev ? op : "redis_plan",
      options: { ...draft.value, operation: op, revision: prev?.revision },
    });
    if (epoch !== n) return;
    if (!prev) plan.value = out;
    else {
      open.value = false;
      draft.value = blank();
      message.success("键操作完成，请按新键名核对");
      void ws.refresh();
    }
  } catch (e) {
    if (n === epoch) {
      error.value = mask(String(e));
      plan.value = undefined;
    }
  } finally {
    if (n === epoch) busy.value = false;
  }
}
defineExpose({ show });
</script>
<template>
  <button @click="show()">新建 Key</button>
  <AModal
    v-if="open"
    :open="open"
    :title="actions[action] + ' · ' + ws.connectionName(ws.current.id)"
    :ok-text="plan ? '继续确认' : '预览'"
    :confirm-loading="busy"
    @ok="submit"
    @cancel="
      () => {
        if (!busy) {
          open = false;
          draft = blank();
        }
      }
    "
  >
    <div class="keys">
      <template v-if="draft.source"
        ><b>原键 {{ mask(draft.source) }}</b>
        <select v-if="!plan" v-model="action" :disabled="busy">
          <option
            v-for="key in [
              'redis_copy',
              'redis_rename',
              'redis_expire',
            ] as const"
            :key="key"
            :value="key"
          >
            {{ actions[key] }}
          </option>
        </select></template
      >
      <fieldset v-if="!plan" class="keys" :disabled="busy">
        <AInput
          v-if="action !== 'redis_expire'"
          v-model:value="draft.destination"
          placeholder="新键名 · 不覆盖已有键"
        />
        <template v-if="create">
          <select v-model="draft.kind" @change="draft.member = ''">
            <option
              v-for="k in ['string', 'hash', 'list', 'set', 'zset']"
              :key="k"
            >
              {{ k }}
            </option>
          </select>
          <AInput
            v-if="['hash', 'zset'].includes(draft.kind)"
            v-model:value="draft.member"
            :placeholder="draft.kind === 'hash' ? '字段名' : '分数'"
          />
          <AInput v-model:value="draft.value" placeholder="初始值或首个成员" />
        </template>
        <label v-if="create || action === 'redis_expire'"
          >过期秒数
          <input
            type="number"
            min="1"
            max="2147483647"
            v-model.number="draft.ttl"
        /></label>
      </fieldset>
      <template v-else>
        <b v-if="action !== 'redis_expire'"
          >目标 {{ mask(draft.destination) }} · {{ plan.kind }}</b
        >
        <span v-if="draft.source"
          >原到期时间
          {{
            Number(plan.expires) < 0
              ? "永不过期"
              : new Date(Number(plan.expires)).toLocaleString()
          }}</span
        >
        <span v-if="create || action === 'redis_expire'"
          >{{ draft.ttl }} 秒后过期，过期不可恢复</span
        ><span v-else
          >沿用原到期时间。{{
            action === "redis_rename" ? "原键名将不可用。" : ""
          }}</span
        >
        <button :disabled="busy" @click="plan = undefined">返回修改</button>
      </template>
      <span class="failure" v-if="error">{{ error }}</span>
    </div></AModal
  >
</template>
<style scoped>
.keys {
  display: grid;
  gap: var(--pad);
  padding: 0;
  border: 0;
  overflow-wrap: anywhere;
}
</style>
