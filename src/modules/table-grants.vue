<script setup lang="ts">
import { ref, computed, watch, onBeforeUnmount } from "vue";
import { Modal, Select as ASelect } from "ant-design-vue";
import { api, type Connection } from "../api/client";
import { mask } from "../api/privacy";
import { useOps } from "../stores/ops";
const props = defineProps<{ db: Connection; schema: string; table: string }>();
const hub = useOps(),
  accounts = ref<string[][]>([]),
  direct = ref<string[][]>([]),
  selected = ref<number>(),
  busy = ref(false),
  error = ref("");
const account = computed(() =>
  selected.value === undefined ? undefined : accounts.value[selected.value],
);
const label = (a: string[]) => mask(a[0] + (a[1] ? "@" + a[1] : ""));
const grants = computed(() =>
  direct.value.filter(
    (r) => r[0] === account.value?.[0] && r[1] === account.value?.[1],
  ),
);
const permissions = ["SELECT", "INSERT", "UPDATE", "DELETE"];
function has(p: string) {
  return grants.value.some((r) => r[2] === p);
}
let generation = 0;
onBeforeUnmount(() => generation++);
async function load(keep?: string[]) {
  const token = ++generation;
  busy.value = true;
  error.value = "";
  selected.value = undefined;
  accounts.value = [];
  direct.value = [];
  try {
    const data = await api<{ accounts: string[][]; direct: string[][] }>(
      "execute",
      {
        id: props.db.id,
        action: "grants",
        requestId: crypto.randomUUID(),
        text: JSON.stringify({ schema: props.schema, table: props.table }),
      },
    );
    if (token !== generation) return;
    accounts.value = data.accounts;
    direct.value = data.direct;
    const index = data.accounts.findIndex(
      (a) => keep && a[0] === keep[0] && a[1] === keep[1],
    );
    if (index >= 0) selected.value = index;
  } catch (e) {
    if (token === generation) error.value = mask(String(e));
  } finally {
    if (token === generation) busy.value = false;
  }
}
watch(
  () => [props.db.id, props.schema, props.table],
  () => load(),
  { immediate: true },
);
function change(permission: string) {
  const a = account.value;
  if (!a || busy.value) return;
  const id = props.db.id,
    token = generation,
    grant = !has(permission);
  const options = {
    account: a[0],
    host: a[1],
    permission,
    schema: props.schema,
    table: props.table,
  };
  Modal.confirm({
    title: (grant ? "授予 " : "撤销 ") + permission + " 直接权限",
    content: [
      hub.title,
      props.db.profile.env,
      props.db.profile.name,
      props.db.profile.database,
      props.schema + "." + props.table,
      label(a),
      "权限变更立即生效。不会改变角色继承或库级权限。",
    ].join(" · "),
    okText: "继续确认",
    cancelText: "取消",
    async onOk() {
      if (token !== generation || account.value !== a || busy.value) return;
      busy.value = true;
      try {
        await api("database_admin", {
          id,
          action: grant ? "table_grant" : "table_revoke",
          options,
        });
        if (token !== generation) return;
        await load(a);
        if (!error.value && has(permission) !== grant)
          error.value = "未核实变更结果，请刷新后检查";
      } catch (e) {
        if (generation === token) error.value = mask(String(e));
      } finally {
        if (token === generation) busy.value = false;
      }
    },
  });
}
</script>
<template>
  <div class="op-line">
    <ASelect
      class="op-grow"
      v-model:value="selected"
      placeholder="选择已有用户或角色"
      show-search
      option-filter-prop="label"
      :options="
        accounts.map((a, value) => ({ value, label: label(a) + ' · ' + a[2] }))
      "
      :disabled="busy"
    /><button :disabled="busy" @click="load(account)">刷新权限</button>
  </div>
  <p v-if="error" role="alert">{{ error }}</p>
  <p v-if="busy">正在核对…</p>
  <p v-if="account">
    所属角色 {{ mask(account[3] || "无") }} · 可见直接权限
    {{ grants.map((r) => r[2]).join("、") || "无" }}
  </p>
  <p>
    仅管理当前表的直接授权，不代表最终有效权限。带转授权的权限不可在此撤销。
  </p>
  <table v-if="account">
    <tbody>
      <tr v-for="p in permissions" :key="p">
        <td>{{ p }}</td>
        <td>{{ has(p) ? "已直接授予" : "未直接授予" }}</td>
        <td>
          <button
            :disabled="
              busy ||
              label(account).includes('*') ||
              grants.some((r) => r[2] === p && r[3] === 'YES')
            "
            @click="change(p)"
          >
            {{ has(p) ? "撤销" : "授予" }} {{ p }}
          </button>
        </td>
      </tr>
    </tbody>
  </table>
</template>
