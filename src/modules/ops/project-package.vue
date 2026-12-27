<script setup lang="ts">
import { computed, ref } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  Checkbox as ACheckbox,
  message,
} from "ant-design-vue";
import { useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { api } from "../../api/client";
import {
  access,
  checkPassword,
  showRecovery,
  unlocked,
} from "../../api/project-access";
import { mask } from "../../api/privacy";
const props = defineProps<{ mode: "export" | "import" }>();
const emit = defineEmits<{ close: [] }>();
type Summary = {
  name: string;
  connections: number;
  ssh: number;
  docker: number;
  credentials: number;
  drivers: number;
  private: number;
};
type Preview = { ticket: string; summary: Summary };
const hub = useOps(),
  ws = useWorkspace(),
  project = hub.project;
const exporting = props.mode === "export",
  preview = ref<Preview>(),
  name = ref(""),
  summary = computed(() => preview.value?.summary);
const include = ref(false),
  proof = ref(""),
  pass = ref(""),
  again = ref(""),
  password = ref(""),
  confirm = ref(""),
  busy = ref(false),
  error = ref("");
const title = computed(() =>
  exporting
    ? "导出项目 · " + mask(hub.projectName(project))
    : preview.value
      ? "确认导入项目"
      : "导入加密项目",
);
const ok = computed(() =>
  exporting
    ? "选择保存位置"
    : preview.value
      ? "创建并导入"
      : "选择项目包并预览",
);
function clear() {
  proof.value = pass.value = again.value = password.value = confirm.value = "";
}
function close() {
  if (!busy.value) {
    clear();
    emit("close");
  }
}
async function submit() {
  if (busy.value) return;
  error.value = "";
  if (exporting) {
    if (checkPassword(pass.value, again.value))
      error.value = "项目包口令至少 8 个字符，最多 1024 字节，两次输入须一致";
    else if (include.value && !proof.value) error.value = "请输入当前项目密码";
  } else if (preview.value) {
    error.value = checkPassword(password.value, confirm.value);
    if (!name.value.trim()) error.value = "请输入新项目名称";
    if (pass.value === password.value)
      error.value = "请使用不同于项目包口令的新项目密码";
  } else if (!pass.value) error.value = "请输入项目包口令";
  if (error.value) return;
  busy.value = true;
  try {
    if (exporting) {
      await access(project);
      const result = await api<Summary | null>("project_export", {
        project,
        passphrase: pass.value,
        password: include.value ? proof.value : null,
      });
      if (!result) return;
      message.success(
        "项目包已保存，包含 " + result.credentials + " 项已保存凭据",
      );
    } else if (!preview.value) {
      const result = await api<Preview | null>("project_preview", {
        passphrase: pass.value,
      });
      if (result) {
        preview.value = result;
        name.value = (result.summary.name + " 副本").slice(0, 64);
      }
      return;
    } else {
      const result = await api<{ id: string; recovery: string }>(
        "project_import",
        {
          ticket: preview.value.ticket,
          passphrase: pass.value,
          name: name.value.trim(),
          password: password.value,
        },
      );
      clear();
      unlocked.add(result.id);
      await ws.inventory();
      if (!hub.hasProject(result.id))
        hub.state.projects.push({ id: result.id, name: name.value.trim() });
      await showRecovery(result.id, {
        mode: "receipt",
        token: result.recovery,
      });
      hub.overview(result.id);
      message.success("已导入为独立项目，未发起连接");
    }
    clear();
    emit("close");
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <a-modal
    open
    :title="title"
    :ok-text="ok"
    :mask-closable="false"
    :keyboard="!busy"
    :closable="!busy"
    :confirm-loading="busy"
    :cancel-button-props="{ disabled: busy }"
    @cancel="close"
    @ok="submit"
  >
    <div class="ops-form">
      <template v-if="!summary">
        <div class="ops-note">
          {{
            exporting
              ? "打包当前项目的数据库、SSH 和 Docker 配置。请另存独立口令，遗失后无法打开此文件。"
              : "只打开可信来源的 .ohproject 文件。预览后将创建新项目，已有项目和连接保持不变。"
          }}
        </div>
        <label class="wide"
          >项目包口令<a-input
            v-model:value="pass"
            type="password"
            aria-label="项目包口令"
            :disabled="busy"
            autocomplete="off"
            placeholder="至少 8 个字符"
        /></label>
        <template v-if="exporting">
          <label class="wide"
            >确认项目包口令<a-input
              v-model:value="again"
              aria-label="确认项目包口令"
              type="password"
              :disabled="busy"
              autocomplete="off"
          /></label>
          <a-checkbox
            v-model:checked="include"
            class="wide"
            :disabled="busy"
            @change="proof = ''"
            >包含已保存的数据库和 SSH 登录密码</a-checkbox
          >
          <label v-if="include" class="wide"
            >当前项目密码<a-input
              v-model:value="proof"
              type="password"
              aria-label="当前项目密码"
              autocomplete="current-password"
              :disabled="busy"
          /></label>
          <div class="ops-note">
            不包含私钥及其口令、驱动文件、模型、草稿或日志。导入后请重新选择私钥，并按需安装驱动。
          </div>
        </template>
      </template>
      <template v-else>
        <div class="ops-note">
          {{ mask(summary.name) }} · 数据库 {{ summary.connections }} · SSH
          {{ summary.ssh }} · Docker {{ summary.docker }} · 凭据
          {{ summary.credentials }}
          <div v-if="summary.private || summary.drivers">
            需重新指定私钥的主机 {{ summary.private }} 台，使用自定义驱动的连接
            {{ summary.drivers }} 个。
          </div>
        </div>
        <label class="wide"
          >新项目名称<a-input
            v-model:value="name"
            aria-label="新项目名称"
            :disabled="busy"
            :maxlength="64"
        /></label>
        <label
          >新项目密码<a-input
            v-model:value="password"
            type="password"
            aria-label="新项目密码"
            autocomplete="new-password"
            :disabled="busy"
        /></label>
        <label
          >确认新密码<a-input
            v-model:value="confirm"
            type="password"
            aria-label="确认新密码"
            autocomplete="new-password"
            :disabled="busy"
        /></label>
        <div class="ops-note">
          预览保留 10
          分钟。导入后请核对主机和指纹再连接。新项目使用独立的密码和恢复密钥。
        </div>
      </template>
      <div v-if="error" role="alert" class="ops-note failure">{{ error }}</div>
    </div>
  </a-modal>
</template>
