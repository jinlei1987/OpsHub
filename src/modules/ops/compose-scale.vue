<script setup lang="ts">
import { ref } from "vue";
import { Modal as AModal, message } from "ant-design-vue";
import { request, preview, scrub, type Container } from "./docker-client";
import type { Asset } from "../../stores/ops";
import { useOps } from "../../stores/ops";
const props = defineProps<{
    asset: Asset;
    row: Container;
    disabled: boolean;
  }>(),
  emit = defineEmits<{ refresh: [] }>();
const hub = useOps(),
  open = ref(false),
  busy = ref(false),
  count = ref(2),
  error = ref("");
type Source = {
  project: string;
  directory: string;
  service: string;
  path: string;
  envFiles: string;
  reference: string;
};
async function scale() {
  if (busy.value || props.disabled) return;
  const { asset, row } = props,
    replicas = count.value;
  const active = () =>
    open.value &&
    hub.page === asset.id &&
    props.row.id === row.id &&
    asset.project === hub.project;
  if (!Number.isInteger(replicas) || replicas < 1 || replicas > 10) {
    error.value = "副本数限 1 至 10";
    return;
  }
  busy.value = true;
  error.value = "";
  let applied = false;
  try {
    const { project, directory, service, path, envFiles } =
      await request<Source>(asset.id, "composeTarget", row.id);
    if (!active()) return;
    const options = {
      project,
      directory,
      service,
      path,
      envFiles,
      name: row.name,
      replicas,
    };
    const p = await request<{
      cancelled?: boolean;
      revision: string;
      ids: string[];
    }>(asset.id, "composeScalePreview", row.id, options);
    if (!active() || p.cancelled) return;
    if (
      !(await preview(
        "调整服务副本数",
        scrub(
          [
            asset.name + " · " + asset.env,
            project + " / " + service,
            path,
            "副本 " + p.ids.length + " → " + replicas,
            p.ids.map((id) => id.slice(0, 12)).join(" · "),
            replicas < p.ids.length
              ? "缩容会移除多余容器，可写层无法恢复。"
              : "将使用现有镜像启动新实例。",
          ].join("\n"),
        ),
      )) ||
      !active()
    )
      return;
    applied = true;
    const result = await request(asset.id, "composeScale", row.id, {
      ...options,
      revision: p.revision,
      ids: p.ids,
    });
    if (!result.cancelled) {
      message.success("已核实运行副本 " + replicas + " 个");
      open.value = false;
    }
  } catch (e) {
    error.value = scrub(String(e));
    if (applied) message.error(error.value);
  } finally {
    busy.value = false;
    if (applied) emit("refresh");
  }
}
</script>
<template>
  <button
    :disabled="disabled || busy"
    @click="
      open = true;
      error = '';
    "
  >
    调整副本
  </button>
  <a-modal
    v-model:open="open"
    title="Compose 扩缩容"
    ok-text="预览副本变化"
    cancel-text="取消"
    :confirm-loading="busy"
    @ok="scale"
  >
    <p>{{ scrub(row.compose + " · " + row.name) }}</p>
    <label
      >目标副本数　<input
        type="number"
        min="1"
        max="10"
        v-model.number="count"
        :disabled="busy"
    /></label>
    <p>
      从 1 号副本操作。仅支持可信配置、无挂载和端口声明的无状态服务。不会修改
      YAML，后续部署可能恢复原数量。
    </p>
    <p class="failure" role="alert" v-if="error">{{ error }}</p>
  </a-modal>
</template>
