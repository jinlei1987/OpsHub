<script setup lang="ts">
import { computed, ref } from "vue";
import { Channel } from "@tauri-apps/api/core";
import {
  Modal as AModal,
  Button as AButton,
  Progress as AProgress,
  Spin as ASpin,
} from "ant-design-vue";
import { version } from "../../package.json";
import { api } from "../api/client";
import { useActivities } from "../stores/activities";
import { sizeLabel } from "../stores/ssh-transfers";
const props = defineProps<{ pending: boolean }>();
type Release = { version: string; notes: string };
type Progress = { received?: number; total?: number; installing?: boolean };
const activities = useActivities();
const blocked = computed(
  () => props.pending || activities.jobs.some((j) => !j.end),
);
const open = ref(false);
const stage = ref<
  | "checking"
  | "current"
  | "available"
  | "confirm"
  | "download"
  | "install"
  | "failed"
>("checking");
const offer = ref<Release>();
const error = ref("");
const progress = ref<Progress>({});
const cancelling = ref(false);
const busy = computed(() =>
  ["checking", "download", "install"].includes(stage.value),
);
function failed(e: unknown) {
  error.value = String(e);
  stage.value = "failed";
}
async function check() {
  if (open.value && busy.value) return;
  open.value = true;
  stage.value = "checking";
  offer.value = undefined;
  try {
    offer.value = (await api<Release | null>("check_update")) ?? undefined;
    stage.value = offer.value ? "available" : "current";
  } catch (e) {
    failed(e);
  }
}
async function install() {
  if (stage.value !== "confirm" || !offer.value || blocked.value) return;
  stage.value = "download";
  progress.value = {};
  cancelling.value = false;
  const channel = new Channel<Progress>();
  channel.onmessage = (p) => {
    if (stage.value !== "download") return;
    progress.value = p;
    if (p.installing) stage.value = "install";
  };
  try {
    await api("install_update", {
      version: offer.value.version,
      progress: channel,
    });
    stage.value = "install";
  } catch (e) {
    if (String(e) === "已取消下载") stage.value = "available";
    else failed(e);
  }
}
async function cancel() {
  cancelling.value = true;
  try {
    await api("cancel_update");
  } catch {
    cancelling.value = false;
  }
}
</script>
<template>
  <button class="update-link" title="检查更新" @click="check">
    <span title="OpsHub 版本">v{{ version }}</span> · 检查更新
  </button>
  <AModal
    v-model:open="open"
    title="OpsHub 软件更新"
    :closable="!busy"
    :keyboard="!busy"
    :mask-closable="false"
  >
    <div class="update-body" aria-live="polite">
      <span>当前版本 v{{ version }}</span>
      <div v-if="stage === 'checking'">
        <ASpin size="small" /> 正在检查 GitHub 正式版…
      </div>
      <strong v-else-if="stage === 'current'">已是最新正式版</strong>
      <div v-else-if="stage === 'failed'" class="failure">{{ error }}</div>
      <template v-else-if="offer">
        <strong>新版本 v{{ offer.version }}</strong>
        <div v-if="stage === 'available'" class="notes">
          {{ offer.notes || "此版本未提供更新说明。" }}
        </div>
        <div v-else-if="stage === 'confirm'">
          确认下载并安装 v{{ offer.version }}？签名验证通过后将退出并重启
          OpsHub，请先保存工作。已有连接配置和自定义驱动将保留。
        </div>
        <div v-else-if="stage === 'download'">
          <ASpin size="small" />
          {{ cancelling ? "正在取消…" : "正在下载并校验签名…" }}
          {{ sizeLabel(progress.received || 0) }}
          <template v-if="progress.total">
            / {{ sizeLabel(progress.total) }}
            <AProgress
              :percent="
                Math.min(
                  100,
                  Math.floor(((progress.received || 0) * 100) / progress.total),
                )
              "
            />
          </template>
        </div>
        <div v-else><ASpin size="small" /> 正在安装，请勿退出…</div>
        <div v-if="blocked && !busy" class="failure">
          请先保存修改、结束事务和任务并断开活动会话，再更新。
        </div>
      </template>
    </div>
    <template #footer>
      <AButton
        v-if="stage === 'download'"
        :disabled="cancelling"
        @click="cancel"
        >取消下载</AButton
      >
      <template v-else-if="!busy">
        <AButton @click="open = false">{{
          offer ? "稍后再说" : "关闭"
        }}</AButton>
        <AButton v-if="stage === 'failed'" type="primary" @click="check"
          >重新检查</AButton
        >
        <AButton
          v-else-if="stage === 'available'"
          type="primary"
          :disabled="blocked"
          @click="stage = 'confirm'"
          >立即更新</AButton
        >
        <AButton
          v-else-if="stage === 'confirm'"
          type="primary"
          :disabled="blocked"
          @click="install"
          >确认更新并重启</AButton
        >
      </template>
    </template>
  </AModal>
</template>
<style scoped>
.update-link {
  height: var(--foot);
  font: inherit;
  color: var(--secondary);
}
.update-body {
  display: grid;
  gap: var(--pad);
  color: var(--text);
  padding-block: var(--gap);
}
.notes {
  white-space: pre-wrap;
  overflow: auto;
  overflow-wrap: anywhere;
  max-height: 40vh;
  user-select: text;
  background: var(--wash);
  padding: var(--pad);
  border-radius: var(--radius);
}
</style>
