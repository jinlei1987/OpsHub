<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { message, Modal } from "ant-design-vue";
import { api, type Connection } from "../api/client";
import { mask, safeDraft } from "../api/privacy";
const props = defineProps<{ db: Connection; view: boolean }>(),
  p = props.db.profile,
  my = p.kind === "mysql";
const name = ref(""),
  role = ref(""),
  host = ref("localhost"),
  secret = ref(""),
  body = ref(""),
  base = ref(""),
  deps = ref<string[]>([]),
  busy = ref(false);
const ops: Record<string, string> = props.view
  ? { create: "新建视图", replace: "修改视图" }
  : {
      create: "新建用户",
      password: "重设密码",
      role: "新建角色",
      join: "加入角色",
      leave: "移出角色",
      grant: my ? "授予全库 SELECT" : "授予 CONNECT",
      revoke: my ? "撤销全库 SELECT" : "撤销 CONNECT",
    };
const op = ref("create"),
  password = computed(
    () => !props.view && ["create", "password"].includes(op.value),
  ),
  membership = computed(() => ["join", "leave"].includes(op.value));
watch([name, op], () => {
  base.value = body.value = secret.value = "";
  deps.value = [];
});
watch(op, (next, prev) => {
  if (!my || props.view) return;
  if (next === "role") host.value = "%";
  else if (prev === "role") host.value = "localhost";
});
async function read() {
  busy.value = true;
  try {
    const r = await api<{ body: string; deps: string[] }>("database_admin", {
      id: props.db.id,
      action: "admin_info",
      options: { op: op.value, name: name.value },
    });
    if (!safeDraft(r.body) || mask(r.body) !== r.body)
      throw Error("定义可能含敏感数据，已停止加载");
    base.value = body.value = r.body;
    deps.value = r.deps.map(mask);
  } catch (e) {
    message.error(String(e));
  } finally {
    busy.value = false;
  }
}
const preview = computed(() =>
  props.view
    ? (op.value === "create" ? "CREATE" : my ? "ALTER" : "CREATE OR REPLACE") +
      " VIEW " +
      (my ? p.database : p.schema || "当前模式") +
      "." +
      name.value +
      " AS " +
      body.value
    : ops[op.value] +
      " · " +
      name.value +
      (my ? "@" + host.value : "") +
      (membership.value ? " → " + role.value + (my ? "@%" : "") : ""),
);
function confirm() {
  const options = {
    op: op.value,
    name: name.value,
    role: role.value,
    host: my && !props.view ? host.value : "",
    body: body.value,
    base: base.value,
    secret: secret.value,
  };
  const id = props.db.id;
  Modal.confirm({
    title: [p.env, p.name, p.database, ops[op.value]].join(" · "),
    content: mask(preview.value) + "。立即生效，变更前请保留原定义或权限。",
    okText: "继续核对",
    cancelText: "取消",
    async onOk() {
      busy.value = true;
      try {
        await api("database_admin", {
          id,
          action: props.view ? "view_save" : "account_change",
          options,
        });
        message.success("已执行，请刷新目录或权限");
        base.value = "";
      } catch (e) {
        message.error(String(e));
      } finally {
        busy.value = false;
        secret.value = "";
      }
    },
  });
}
</script>
<template>
  <fieldset :disabled="busy" class="admin">
    <legend>{{ view ? "视图设计" : "服务器账号与角色" }}</legend>
    <div class="op-line">
      <select v-model="op">
        <option v-for="(v, k) in ops" :key="k" :value="k">{{ v }}</option>
      </select>
      <input
        v-model.trim="name"
        :placeholder="view ? '视图名称' : '账号或角色名称'"
      />
      <input
        v-if="!view && my"
        v-model.trim="host"
        :readonly="op === 'role'"
        placeholder="来源主机"
      />
      <input
        v-if="membership"
        v-model.trim="role"
        :placeholder="my ? '角色名（来源 %）' : '角色名'"
      />
      <input
        v-if="password"
        v-model="secret"
        type="password"
        autocomplete="new-password"
        placeholder="新密码，至少 8 位"
      />
      <button v-if="view && op === 'replace'" :disabled="!name" @click="read">
        读取定义和依赖
      </button>
    </div>
    <template v-if="view"
      ><small
        >仅支持普通 SELECT 视图，重新定义前请核对原安全属性。可见依赖最多 200
        条。</small
      >
      <div v-for="line in deps" :key="line">{{ line }}</div>
      <textarea rows="10" v-model="body" placeholder="SELECT …" />
    </template>
    <pre>{{ mask(preview) }}</pre>
    <button
      class="primary"
      :disabled="
        p.readOnly ||
        !name ||
        (view && (!body || (op === 'replace' && !base) || !safeDraft(body))) ||
        (password && secret.length < 8) ||
        (membership && !role)
      "
      @click="confirm"
    >
      预览并确认
    </button>
  </fieldset>
</template>
<style scoped>
.admin {
  display: grid;
  gap: var(--lg);
  min-width: 0;
  border: none;
}
.admin .op-line {
  flex-wrap: wrap;
}
.admin input,
.admin select,
.admin textarea {
  background: var(--bg);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  padding: var(--gap);
  color: var(--ink);
}
.admin button {
  justify-self: start;
}
.admin textarea {
  width: 100%;
}
.admin textarea,
.admin pre {
  font-family: monospace;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: inherit;
  background: transparent;
}
</style>
