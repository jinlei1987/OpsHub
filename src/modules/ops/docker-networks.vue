<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { Input as AInput, Select as ASelect, message } from "ant-design-vue";
import { type Container, request, preview, scrub } from "./docker-client";
const props = defineProps<{
  assetId: string;
  target: string;
  rows: Container[];
  list: string[][];
}>();
const emit = defineEmits<{ reload: [] }>();
const service = ref("create"),
  name = ref(""),
  container = ref(""),
  busy = ref(false);
const choices = computed(() =>
  props.list
    .filter((r) => r[1] === "bridge" && r[2] === "local" && r[0] !== "bridge")
    .map((r) => ({ value: r[0], label: scrub(r[0]) })),
);
const targets = computed(() =>
  props.rows.filter((c) => !c.compose && c.state === "running"),
);
watch(service, () => {
  name.value = "";
  container.value = "";
});
async function save() {
  if (busy.value) return;
  const id = container.value,
    options = {
      service: service.value,
      name: name.value,
      project: targets.value.find((c) => c.id === id)?.name || "",
    };
  busy.value = true;
  try {
    const plan = await request<{ revision: string; text: string }>(
      props.assetId,
      "networkPlan",
      id,
      options,
    );
    if (!(await preview("确认网络变更", props.target + "\n" + plan.text)))
      return;
    const r = await request(props.assetId, "networkApply", id, {
      ...options,
      revision: plan.revision,
    });
    if (!r.cancelled) {
      message.success("网络变更已核对");
      emit("reload");
    }
  } catch (e) {
    message.error(scrub(String(e)));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="op-line">
    <select v-model="service" aria-label="网络操作" :disabled="busy">
      <option value="create">创建网络</option>
      <option value="join">加入网络</option>
      <option value="leave">退出网络</option>
    </select>
    <AInput
      v-if="service === 'create'"
      v-model:value="name"
      placeholder="自定义 bridge 网络名称"
      :disabled="busy"
    />
    <template v-else>
      <ASelect
        class="network"
        v-model:value="name"
        aria-label="选择网络"
        :disabled="busy"
        :options="choices"
      />
      <ASelect
        class="network"
        v-model:value="container"
        aria-label="选择容器"
        :disabled="busy"
        :options="targets.map((c) => ({ label: scrub(c.name), value: c.id }))"
      /> </template
    ><button
      class="op-stroke"
      :disabled="busy || !name || (service !== 'create' && !container)"
      @click="save"
    >
      预览网络变更
    </button>
  </div>
</template>
<style scoped>
.network {
  flex: 1;
  min-width: 0;
}
</style>
