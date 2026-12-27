<script setup lang="ts">
import { onMounted, ref } from "vue";
import { Modal as AModal, Button as AButton, message } from "ant-design-vue";
import { Archive, History } from "lucide-vue-next";
import { api } from "../../api/client";
const emit = defineEmits<{ close: [] }>();
type Snapshot = {
  id: string;
  kind: "daily" | "manual" | "upgrade" | "before";
  created: number;
  connections: number;
  assets: number;
  size: number;
};
const kinds = {
  daily: "每日自动",
  manual: "手动备份",
  upgrade: "升级前",
  before: "恢复前",
};
const items = ref<Snapshot[]>([]),
  busy = ref(false),
  notice = ref(""),
  error = ref("");
const when = (s: Snapshot) => new Date(s.created / 1000).toLocaleString();
async function load(create = false) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    const response = await api<{ items: Snapshot[]; notice: string }>(
      "workspace_backups",
      { create },
    );
    items.value = response.items;
    notice.value = response.notice;
    if (create) message.success("已备份当前工作区");
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
function restore(s: Snapshot) {
  if (busy.value) return;
  AModal.confirm({
    title: "恢复 " + when(s) + " 的工作区？",
    content:
      "将替换全部项目的本机设置、保存的凭据、回收副本和工作区草稿。请确认保留了备份当时的密码或恢复密钥。重启前请保存工作。",
    okText: "继续核对",
    cancelText: "取消",
    okType: "danger",
    async onOk() {
      busy.value = true;
      error.value = "";
      try {
        if (await api<boolean>("workspace_restore", { id: s.id })) return;
      } catch (e) {
        error.value = String(e);
      }
      busy.value = false;
    },
  });
}
onMounted(() => load());
</script>
<template>
  <a-modal
    open
    title="工作区备份与恢复"
    :footer="null"
    :mask-closable="false"
    :keyboard="!busy"
    :closable="!busy"
    @cancel="!busy && emit('close')"
  >
    <div class="ops-form">
      <div class="wide op-line">
        <span class="op-grow">全部项目 · 本机保存</span>
        <a-button type="primary" :loading="busy" @click="load(true)"
          ><Archive />立即备份</a-button
        >
      </div>
      <div class="ops-note">
        每天首次启动和升级前自动备份，保留最近 7
        份。手动和恢复前的备份单独保留。恢复不改业务库或驱动，不包含私钥文件及浏览器本地设置。
      </div>
      <div v-if="notice" class="ops-note">{{ notice }}</div>
      <div v-if="error" role="alert" class="ops-note failure">{{ error }}</div>
      <div class="wide snapshot-list">
        <div v-for="s in items" :key="s.id" class="op-line snapshot">
          <div class="op-grow">
            <div>{{ when(s) }} · {{ kinds[s.kind] }}</div>
            <small
              >连接 {{ s.connections }} · 运维资源 {{ s.assets }} ·
              {{ Math.ceil(s.size / 1024) }} KiB</small
            >
          </div>
          <a-button :disabled="busy" @click="restore(s)"
            ><History />恢复</a-button
          >
        </div>
        <div v-if="!busy && !items.length && !error" class="ops-note">
          暂无备份，可点击「立即备份」保存当前工作区。
        </div>
      </div>
    </div>
  </a-modal>
</template>
<style scoped>
.snapshot-list {
  overflow: auto;
  max-height: 45vh;
}
.snapshot {
  padding-block: var(--pad);
  border-top: 1px solid var(--line);
}
.snapshot small {
  color: var(--secondary);
  font-size: var(--small);
}
</style>
