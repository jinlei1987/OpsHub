<script setup lang="ts">
import { ref, watch } from "vue";
import { Modal, message } from "ant-design-vue";
import { api } from "../../api/client";
import { mask } from "../../api/privacy";
const props = defineProps<{ session: string; target: string }>();
const ops = {
  report: "主机巡检",
  systemInfo: "系统环境",
  accounts: "用户和组",
  last: "最近登录",
  keys: "当前用户授权行摘要",
  newUser: "新建用户",
  newGroup: "新建组",
  join: "加入组",
  leave: "退出组",
  keyAdd: "添加本人公钥",
  keyRemove: "按行摘要撤销本人公钥",
};
const op = ref<keyof typeof ops>("report"),
  value = ref(""),
  group = ref(""),
  busy = ref(false),
  result = ref("");
watch(op, () => {
  value.value = group.value = result.value = "";
});
function run() {
  const write = !["report", "systemInfo", "accounts", "last", "keys"].includes(
    op.value,
  );
  const unit = JSON.stringify({
    op: op.value,
    value: value.value,
    group: group.value,
  });
  const label = ops[op.value];
  async function go() {
    busy.value = true;
    result.value = "";
    try {
      const rows = await api<string[]>("ssh_host", {
        session: props.session,
        action: write ? "linuxChange" : "linuxInfo",
        unit,
      });
      result.value = mask(
        [props.target, label, new Date().toLocaleString(), ...rows].join("\n"),
      );
      value.value = "";
    } catch (e) {
      message.error(mask(String(e)));
    } finally {
      busy.value = false;
    }
  }
  if (write)
    Modal.confirm({
      title: mask(props.target) + " · " + label,
      content:
        mask(
          (op.value === "keyAdd" ? "…" + value.value.slice(-16) : value.value) +
            " " +
            group.value,
        ) + "，按当前权限执行。修改授权可能影响登录。",
      okText: "继续确认",
      cancelText: "取消",
      onOk: go,
    });
  else void go();
}
</script>
<template>
  <div style="overflow: auto; padding: var(--pad)">
    <div class="op-line" style="flex-wrap: wrap">
      <select :disabled="busy" v-model="op">
        <option v-for="(v, k) in ops" :key="k" :value="k">{{ v }}</option>
      </select>
      <input
        v-if="
          !['report', 'systemInfo', 'accounts', 'last', 'keys'].includes(op)
        "
        v-model.trim="value"
        :placeholder="
          op === 'keyAdd'
            ? 'OpenSSH 公钥（不含备注）'
            : op === 'keyRemove'
              ? '授权行 SHA256'
              : '账号或组名'
        "
      />
      <input
        v-if="['join', 'leave'].includes(op)"
        placeholder="用户组"
        v-model.trim="group"
      />
      <button class="primary" :disabled="busy" @click="run">
        {{ busy ? "处理中…" : "执行" }}
      </button>
      <a
        v-if="op === 'report' && result"
        download="inspection.txt"
        :href="'data:text/plain;charset=utf-8,' + encodeURIComponent(result)"
        >下载报告</a
      >
    </div>
    <pre>{{ result }}</pre>
  </div>
</template>
<style scoped>
input,
select {
  border: 1px solid var(--line);
  border-radius: var(--radius);
  padding: var(--gap);
  color: var(--ink);
  background: var(--bg);
}
pre {
  padding: var(--pad);
  background: var(--wash);
  color: var(--ink);
  margin-top: var(--pad);
  border-radius: var(--radius);
}
</style>
