<script setup lang="ts">
import { computed, ref } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  Button as AButton,
  Checkbox as ACheckbox,
} from "ant-design-vue";
import { Copy } from "lucide-vue-next";
import { api } from "../../api/client";
import { copyText } from "../../api/clipboard";
import { mask } from "../../api/privacy";
import {
  checkPassword,
  recoveryPrompt,
  unlocked,
} from "../../api/project-access";
import { useOps } from "../../stores/ops";

const hub = useOps();
const { project, action, done } = recoveryPrompt.value!;
const receipt = ref(action.mode === "receipt" ? action.token : "");
const reset = action.mode === "reset";
const unavailable = action.mode === "reset" && !action.available;
const replace = action.mode === "issue" && action.replace;
const pending = ref(false),
  confirmed = ref(false),
  saved = ref(false);
const proof = ref(""),
  next = ref(""),
  again = ref(""),
  error = ref("");
const title = computed(() =>
  receipt.value
    ? "保存恢复密钥"
    : reset
      ? "重置项目密码"
      : replace
        ? "更换恢复密钥"
        : "生成恢复密钥",
);
const disabled = computed(
  () =>
    !proof.value ||
    (reset && (!next.value || !again.value)) ||
    ((reset || replace) && !confirmed.value),
);

function clear() {
  proof.value = next.value = again.value = error.value = "";
}
function finish() {
  if (pending.value || (receipt.value && !saved.value)) return;
  const ok = !!receipt.value;
  clear();
  receipt.value = "";
  recoveryPrompt.value = undefined;
  done(ok);
}
async function submit() {
  if (pending.value || disabled.value || receipt.value || unavailable) return;
  error.value = reset ? checkPassword(next.value, again.value) : "";
  if (error.value) return;
  pending.value = true;
  try {
    if (reset) {
      receipt.value = await api<string>("project_reset_password", {
        project,
        recovery: proof.value.trim(),
        new: next.value,
      });
      unlocked.add(project);
    } else {
      receipt.value = await api<string>("project_recovery_issue", {
        project,
        password: proof.value,
        replace,
      });
    }
    clear();
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = false;
  }
}
</script>
<template>
  <a-modal
    open
    :title="title + ' · ' + mask(hub.projectName(project))"
    :z-index="3200"
    :mask-closable="false"
    :closable="!pending && !receipt"
    :keyboard="!pending && !receipt"
    @cancel="finish"
  >
    <div class="ops-form">
      <template v-if="receipt">
        <div class="wide">
          {{
            reset ? "密码已重置，项目已解锁。" : ""
          }}恢复密钥仅在此处提供一次。请保存在独立的密码管理器中，切勿分享。
        </div>
        <div class="wide op-line">
          <a-input
            class="op-grow"
            aria-label="新恢复密钥"
            type="password"
            autocomplete="off"
            readonly
            :value="receipt"
          />
          <a-button @click="copyText(receipt)"><Copy />复制密钥</a-button>
        </div>
        <div class="ops-note">
          复制后请及时清除剪贴板。{{
            reset || replace ? "原恢复密钥已失效。" : ""
          }}丢失后可用项目密码更换。
        </div>
        <a-checkbox v-model:checked="saved" class="wide"
          >我已单独保存恢复密钥</a-checkbox
        >
      </template>
      <div v-else-if="unavailable" class="ops-note">
        此项目尚未生成恢复密钥。请用原密码解锁后，从项目锁菜单选择「生成恢复密钥」。如果忘记了密码，请保留工作区和备份。旧系统凭据无法代替项目密码解密数据。
      </div>
      <template v-else>
        <label class="wide"
          >{{ reset ? "项目恢复密钥" : "当前项目密码" }}
          <a-input
            v-model:value="proof"
            :aria-label="reset ? '项目恢复密钥' : '当前项目密码'"
            type="password"
            :autocomplete="reset ? 'off' : 'current-password'"
            :placeholder="reset ? '粘贴以 OH1- 开头的恢复密钥' : ''"
            :disabled="pending"
            autofocus
          />
        </label>
        <template v-if="reset">
          <label
            >新项目密码<a-input
              v-model:value="next"
              aria-label="新项目密码"
              type="password"
              autocomplete="new-password"
              :disabled="pending"
              placeholder="至少 8 个字符"
          /></label>
          <label
            >确认新密码<a-input
              v-model:value="again"
              aria-label="确认新密码"
              type="password"
              autocomplete="new-password"
              :disabled="pending"
          /></label>
        </template>
        <div class="ops-note">
          {{
            reset
              ? "重置后使用新密码解锁，已保存的凭据、草稿和备份保持不变。"
              : "验证项目密码后生成恢复密钥。以后忘记密码时，可用它重设密码。"
          }}
        </div>
        <a-checkbox
          v-if="reset || replace"
          v-model:checked="confirmed"
          :disabled="pending"
          class="wide"
          >我确认更换恢复密钥，原密钥将立即失效</a-checkbox
        >
        <div v-if="error" role="alert" class="ops-note failure">
          {{ error }}
        </div>
      </template>
    </div>
    <template #footer>
      <a-button v-if="unavailable" @click="finish">返回</a-button>
      <a-button
        v-else-if="receipt"
        type="primary"
        :disabled="!saved"
        @click="finish"
        >完成</a-button
      >
      <template v-else>
        <a-button :disabled="pending" @click="finish">取消</a-button>
        <a-button
          type="primary"
          :loading="pending"
          :disabled="disabled"
          @click="submit"
          >{{
            reset ? "确认重置密码" : replace ? "确认更换" : "生成恢复密钥"
          }}</a-button
        >
      </template>
    </template>
  </a-modal>
</template>
