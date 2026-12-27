<script setup lang="ts">
import { ref, computed, watch } from "vue";
import {
  Checkbox as ACheckbox,
  Modal as AModal,
  Input as AInput,
  message,
} from "ant-design-vue";
import { CopyPlus } from "lucide-vue-next";
import { mask, isSensitiveName } from "../../api/privacy";
import { api } from "../../api/client";
const props = defineProps<{
  visible: boolean;
  options: { session: string; label: string }[];
}>();
const open = ref(false),
  selected = ref<string[]>([]),
  text = ref(""),
  review = ref(false),
  busy = ref(false);
const targets = computed(() =>
  props.options.filter((o) => selected.value.includes(o.session)),
);
const valid = computed(
  () =>
    targets.value.length >= 2 &&
    text.value.trim() &&
    !/[\p{Cc}\p{Cf}\u2028\u2029]/u.test(text.value) &&
    !isSensitiveName(text.value) &&
    mask(text.value) === text.value,
);
function toggle(id: string, checked: boolean) {
  selected.value = checked
    ? [...selected.value, id]
    : selected.value.filter((v) => v !== id);
}
function reset() {
  open.value = review.value = false;
  text.value = "";
  selected.value = [];
}
watch(() => [props.visible, JSON.stringify(props.options)].join(":"), reset);
async function submit() {
  if (!props.visible || !open.value || !valid.value || busy.value) return;
  if (!review.value) {
    review.value = true;
    return;
  }
  busy.value = true;
  const recipients = targets.value,
    body = text.value;
  try {
    const results = await Promise.allSettled(
      recipients.map((o) =>
        api("ssh_interact", { session: o.session, text: body, close: false }),
      ),
    );
    const failed = recipients.filter(
      (_, i) => results[i].status === "rejected",
    );
    if (failed.length)
      message.error("未发出 · " + failed.map((x) => x.label).join("、"));
    else message.success("已同步输入，请在各终端检查后回车");
  } finally {
    busy.value = false;
    reset();
  }
}
</script>
<template>
  <button title="同步输入" :disabled="options.length < 2" @click="open = true">
    <CopyPlus />同步输入
  </button>
  <a-modal
    :open="open"
    title="同步输入"
    :ok-button-props="{ disabled: !valid }"
    :confirm-loading="busy"
    :ok-text="review ? '确认发送' : '预览目标'"
    cancel-text="取消"
    @ok="submit"
    @cancel="reset"
  >
    <p>
      仅本标签内同环境的在线终端。只发送一次文本，不附带回车。请核对每个终端当前的输入状态，勿发送密码。
    </p>
    <template v-if="!review">
      <div v-for="o in options" :key="o.session">
        <a-checkbox
          :checked="selected.includes(o.session)"
          @change="(e) => toggle(o.session, !!e.target.checked)"
          >{{ o.label }}</a-checkbox
        >
      </div>
      <a-input
        v-model:value="text"
        placeholder="输入要同步的单行文本"
        :maxlength="1024"
      />
      <p v-if="text && targets.length >= 2 && !valid">
        请移除敏感信息或控制字符。
      </p>
    </template>
    <template v-else
      ><p v-for="o in targets" :key="o.session">{{ o.label }}</p>
      <pre>{{ text }}</pre>
    </template>
  </a-modal>
</template>
<style scoped>
div {
  margin-bottom: var(--gap);
}
pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
