<script setup lang="ts">
import { ref, watch } from "vue";
import {
  Modal as AModal,
  Button as AButton,
  Input as AInput,
  message,
} from "ant-design-vue";
import {
  promptAccess as request,
  recoveryPrompt,
  showRecovery,
  importLegacy,
  type ImportRow,
  checkPassword,
  passwordHint,
} from "../../api/project-access";
import { api } from "../../api/client";
import { mask } from "../../api/privacy";
import { useOps } from "../../stores/ops";
const hub = useOps(),
  password = ref(""),
  again = ref(""),
  busy = ref(false),
  error = ref("");
const report = ref<ImportRow[]>([]);
async function retry(row: ImportRow) {
  if (!request.value || busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    const items = await importLegacy(request.value.project, row.id);
    row.status =
      Array.isArray(items) && items.length ? items[0].status : "状态已变化";
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
watch(request, (r) => {
  password.value = again.value = error.value = "";
  report.value = [];
});
function finish(ok: boolean) {
  const r = request.value;
  request.value = undefined;
  r?.done(ok);
}
async function forgot() {
  const r = request.value;
  if (!r || busy.value) return;
  password.value = error.value = "";
  if (await showRecovery(r.project, { mode: "reset", available: r.recovery })) {
    if (r.importing) message.info("已重置密码。请再次选择导入旧系统凭据。");
    finish(true);
  }
}
async function submit() {
  const r = request.value;
  if (!r || busy.value || (!r.reuseKey && !password.value)) return;
  error.value = r.setup ? checkPassword(password.value, again.value) : "";
  if (error.value) return;
  busy.value = true;
  try {
    if (r.reuseKey) {
      if (report.value.length) {
        finish(true);
        return;
      }
      const result = await importLegacy(r.project);
      if (Array.isArray(result) && result.length) {
        report.value = result;
        return;
      }
      const count = Array.isArray(result) ? result.length : result;
      if (count)
        message.success("已导入并校验 " + count + " 项，旧凭据已保留。");
      else
        message.info(
          "没有找到可导入的旧凭据。连接时请补填密码并勾选长期记住。",
        );
      finish(true);
      return;
    }
    const { recovery } = await api<{
      count: number;
      recovery: string | null;
    }>("project_access", {
      project: r.project,
      password: password.value,
      setup: r.setup,
      migrate: false,
    });
    password.value = again.value = "";
    if (recovery)
      await showRecovery(r.project, { mode: "receipt", token: recovery });
    finish(true);
  } catch (e) {
    error.value = String(e).startsWith("PROJECT_LOCKED:")
      ? "项目已锁定，请关闭弹窗后重新解锁。"
      : String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <a-modal
    v-if="request && !recoveryPrompt"
    open
    :z-index="3000"
    :mask-closable="false"
    :keyboard="!busy"
    :title="
      (request.setup
        ? '设置项目密码'
        : request.importing
          ? '导入旧凭据'
          : '解锁项目') +
      ' · ' +
      mask(hub.projectName(request.project))
    "
    :closable="!busy"
    :cancel-text="
      report.length ? '关闭' : request.reuseKey ? '暂不导入' : '取消'
    "
    :ok-text="
      request.reuseKey
        ? report.length
          ? '完成'
          : '一键导入'
        : request.setup
          ? '设置并解锁'
          : request.importing
            ? '确认导入'
            : '解锁'
    "
    :confirm-loading="busy"
    :ok-button-props="{ disabled: !request.reuseKey && !password }"
    :cancel-button-props="{ disabled: busy }"
    @ok="submit"
    @cancel="!busy && finish(!!report.length)"
  >
    <div
      v-if="report.length"
      class="ops-form"
      style="max-height: 55vh; overflow: auto"
    >
      <div class="wide ops-note">
        已导入并校验 {{ report.filter((r) => r.status === "已导入").length }} /
        {{ report.length }} 项。未找到的凭据可在连接时补填。授权失败可单独重试。
      </div>
      <div class="wide op-line" v-for="row in report" :key="row.id">
        <b class="op-grow">{{ mask(row.label) }}</b><span>{{
          row.status
        }}</span>
        <a-button
          v-if="row.status !== '已导入'"
          :disabled="busy"
          @click="retry(row)"
          >重试</a-button
        >
      </div>
      <div v-if="error" class="ops-note failure" role="alert">{{ error }}</div>
    </div>
    <div v-else-if="request.reuseKey" class="ops-form">
      <div class="wide">
        <strong v-if="request.legacyCount"
          >有
          {{ request.legacyCount }}
          项资源曾选择记住密码，当前项目尚未保存对应凭据。</strong
        >
        <strong v-else>从系统凭据库导入本项目的旧凭据和副本密钥。</strong>
      </div>
      <div class="ops-note">
        项目已解锁，无需再次输入项目密码。确认后将查找本项目的旧凭据和副本密钥，加密保存到当前项目。系统可能请求授权，原件会保留，已保存的凭据不会被覆盖。
      </div>
      <div v-if="error" class="ops-note failure" role="alert">{{ error }}</div>
    </div>
    <div v-else class="ops-form">
      <div class="wide password-field">
        <span class="op-line"
          ><label for="unlock-password">项目密码</label
          ><span class="op-grow"></span
          ><a-button
            v-if="!request.setup"
            type="link"
            size="small"
            :disabled="busy"
            @click="forgot"
            >忘记密码？</a-button
          ></span
        ><a-input
          id="unlock-password"
          v-model:value="password"
          type="password"
          aria-label="项目密码"
          :autocomplete="request.setup ? 'new-password' : 'current-password'"
          autofocus
          :disabled="busy"
          @pressEnter="submit"
        />
      </div>
      <label v-if="request.setup" class="wide"
        >确认项目密码<a-input
          v-model:value="again"
          type="password"
          aria-label="确认项目密码"
          autocomplete="new-password"
          :disabled="busy"
          @pressEnter="submit"
      /></label>
      <div class="ops-note">
        {{
          request.setup
            ? passwordHint
            : "解锁后可在本次使用中切换标签和重连，手动锁定或退出后失效。"
        }}
      </div>
      <div v-if="error" class="ops-note failure" role="alert">{{ error }}</div>
    </div>
  </a-modal>
</template>
