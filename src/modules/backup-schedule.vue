<script setup lang="ts">
import { onMounted, computed, ref } from "vue";
import {
  Button as AButton,
  InputPassword as AInputPassword,
  Select as ASelect,
  Alert as AAlert,
  Modal,
  message,
} from "ant-design-vue";
import { api } from "../api/client";
import { mask } from "../api/privacy";
const props = defineProps<{ id: string }>();
const emit = defineEmits<{ restore: []; busy: [state: boolean] }>();
type Plan = {
  hours: number;
  directory: string;
  changed: boolean;
  last?: number;
  success?: boolean;
  next: number;
};
const status = ref<Plan | null>(),
  busy = ref(false),
  error = ref(""),
  pass = ref(""),
  again = ref(""),
  hours = ref(24);
const time = (n: number) => new Date(n * 1000).toLocaleString();
type Item = {
  uid: string;
  time: number;
  size: number | null;
  name?: string;
  scheduled: boolean;
};
const rows = ref<Item[]>([]),
  keep = ref(7);
const eligible = computed(
  () =>
    new Set(
      rows.value
        .filter((r) => r.scheduled && r.size)
        .slice(keep.value)
        .map((r) => r.uid),
    ),
);
async function refreshFiles() {
  rows.value =
    (await api<Item[]>("backup_history", { id: props.id, action: "list" })) ??
    [];
}
async function verify(row: Item, action = "verify") {
  if (busy.value) return;
  busy.value = true;
  emit("busy", true);
  try {
    await api("backup_history", {
      action,
      id: props.id,
      uid: row.uid,
      keep: keep.value,
    });
    message.success(action === "verify" ? "SHA-256 与备份时一致" : "已清理");
    await refreshFiles();
  } catch (e) {
    message.error(mask(String(e)));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
function clean(r: Item) {
  Modal.confirm({
    title: "清理旧定时备份",
    content: "只移除所选文件 " + mask(r.name || "") + "，不可撤销。",
    okText: "继续核对",
    onOk: () => verify(r, "cleanup"),
  });
}
async function run(action: "status" | "save" | "stop") {
  if (busy.value) return;
  busy.value = true;
  emit("busy", true);
  error.value = "";
  const id = props.id;
  try {
    if (action !== "status") {
      await api("backup_schedule", {
        action,
        id,
        ...(action === "save"
          ? { hours: hours.value, passphrase: pass.value }
          : {}),
      });
      pass.value = again.value = "";
    }
    status.value = await api<Plan | null>("backup_schedule", {
      id,
      action: "status",
    });
    if (status.value) hours.value = status.value.hours;
    await refreshFiles();
  } catch (e) {
    error.value = mask(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
onMounted(() => run("status"));
</script>
<template>
  <div class="op-line">
    <strong class="op-grow">JDBC · 全部普通表的结构和数据</strong
    ><a-button :loading="busy" @click="run('status')">刷新</a-button>
  </div>
  <section v-if="status" class="ops-note">
    <strong
      >每 {{ status.hours }} 小时 ·
      {{
        status.changed ? "目标已变化，请重新设置" : "下次 " + time(status.next)
      }}</strong
    >
    <p>{{ mask(status.directory) }}</p>
    <p>
      {{
        status.last
          ? "上次 " +
            time(status.last) +
            (status.success ? " 成功" : " 失败，请检查连接和目录")
          : "等待首次备份"
      }}
    </p>
    <div class="op-line">
      <a-button danger :disabled="busy" @click="run('stop')">停用计划</a-button>
      <a-button :disabled="busy" @click="emit('restore')"
        >选择文件恢复</a-button
      >
    </div>
  </section>
  <details v-if="rows.length">
    <summary>
      备份记录 · {{ rows.length }} 条
      {{ rows[0]?.size ? "" : " · 最近一次失败" }}
    </summary>
    <label
      >清理时保留最近
      <select v-model="keep">
        <option v-for="v in [1, 3, 7, 14, 30]" :key="v" :value="v">
          {{ v }} 份
        </option>
      </select>
      成功定时备份，需手动确认</label
    >
    <div v-for="r in rows" :key="r.uid" class="op-line">
      <span class="op-grow"
        >{{ time(r.time) }} · {{ r.scheduled ? "计划" : "手动" }} ·
        {{ r.size ? (r.size / 1024).toFixed(1) + " KiB" : "失败" }}<br />{{
          mask(r.name || "")
        }}</span
      >
      <button v-if="r.name" :disabled="busy" @click="verify(r)">校验</button
      ><button
        class="failure"
        v-if="eligible.has(r.uid) && r.name"
        :disabled="busy"
        @click="clean(r)"
      >
        清理
      </button>
    </div>
  </details>
  <label
    >备份间隔<a-select
      v-model:value="hours"
      :disabled="busy"
      :options="
        [1, 6, 12, 24, 168].map((value) => ({
          value,
          label: '每 ' + value + ' 小时',
        }))
      "
  /></label>
  <div class="op-line">
    <label
      >独立备份口令<a-input-password
        v-model:value="pass"
        :disabled="busy"
        autocomplete="new-password"
        :maxlength="256"
        placeholder="至少 8 个字符"
    /></label>
    <label
      >确认口令<a-input-password
        v-model:value="again"
        :disabled="busy"
        autocomplete="new-password"
        :maxlength="256"
        placeholder="再输入一次"
    /></label>
  </div>
  <small
    >仅在 OpsHub
    运行、项目已解锁且连接凭据可用时执行。到期后每分钟检查，错过多次只补一次。文件不会自动清理，请留意可用空间。</small
  >
  <small
    >口令由项目密钥加密保存。恢复时需要原口令，更换或停用前请另行保管。</small
  >
  <a-alert v-if="error" type="warning" :message="error" />
  <a-button
    type="primary"
    :disabled="
      busy ||
      status === undefined ||
      !pass.trim() ||
      Array.from(pass).length < 8 ||
      pass !== again
    "
    @click="run('save')"
    >{{ status ? "选择目录并替换计划" : "选择目录并启用计划" }}</a-button
  >
</template>
