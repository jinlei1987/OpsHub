<script setup lang="ts">
import { ref, computed, watch } from "vue";
import { Modal as AModal, Modal, message } from "ant-design-vue";
import { blank, useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { api, names } from "../../api/client";
import { mask } from "../../api/privacy";
import { parseHosts } from "./ssh-config";
const props = defineProps<{ project: string; env: string }>(),
  emit = defineEmits<{ done: [] }>();
const hub = useOps(),
  ws = useWorkspace(),
  open = ref(false),
  busy = ref(false),
  count = ref(0);
const rows = ref<
  (ReturnType<typeof parseHosts>["hosts"][number] & {
    chosen: boolean;
    duplicate: boolean;
  })[]
>([]);
const selected = computed(() =>
  rows.value.filter((x) => x.chosen && !x.duplicate),
);
watch(
  () => [props.project, props.env],
  () => {
    if (!busy.value) open.value = false;
  },
);
async function parse(e: Event) {
  const el = e.target as HTMLInputElement,
    f = el.files?.[0];
  el.value = "";
  if (!f) return;
  try {
    if (f.size > 524288) throw Error("请选择 512 KiB 内的 SSH config 文件");
    const { hosts, skipped } = parseHosts(await f.text());
    count.value = skipped;
    rows.value = hosts.map((v, i) => {
      const duplicate =
        hub.state.assets.some(
          (a) =>
            a.kind === "ssh" &&
            a.project === hub.projectScope(props.project) &&
            a.env === props.env &&
            (a.name === v.name ||
              (a.host === v.host && a.port === v.port && a.user === v.user)),
        ) ||
        hosts
          .slice(0, i)
          .some(
            (a) => a.host === v.host && a.port === v.port && a.user === v.user,
          );
      return { ...v, chosen: !duplicate, duplicate };
    });
    open.value = true;
  } catch (e) {
    message.error(String(e));
  }
}
function save() {
  const { project, env } = props,
    items = selected.value;
  Modal.confirm({
    title: "再次确认导入 " + items.length + " 台服务器",
    content: mask(
      hub.projectName(project) +
        " · " +
        names[env] +
        " · 仅新建资源，不发起登录。",
    ),
    okText: "确认导入",
    cancelText: "取消",
    async onOk() {
      if (
        !open.value ||
        project !== props.project ||
        env !== props.env ||
        busy.value
      )
        return;
      busy.value = true;
      let n = 0;
      try {
        for (const row of items) {
          const { host, user, name, port } = row;
          await api("asset_save", {
            asset: {
              ...blank("ssh", project, env),
              ssh: undefined,
              host,
              user,
              name,
              port,
            },
            secret: "",
            forget: false,
          });
          row.chosen = false;
          row.duplicate = true;
          n++;
        }
      } catch (e) {
        message.error(mask(String(e)));
      } finally {
        busy.value = false;
        await ws.inventory();
        message.info("已新建 " + n + " 台");
        if (n === items.length) {
          open.value = false;
          emit("done");
        }
      }
    },
  });
}
</script>
<template>
  <label class="wide"
    >导入 SSH config<input
      type="file"
      :disabled="!hub.hasProject(project)"
      @change="parse"
  /></label>
  <AModal
    v-model:open="open"
    title="从 SSH config 导入"
    :confirm-loading="busy"
    :closable="!busy"
    :mask-closable="false"
    :keyboard="!busy"
    :cancel-button-props="{ disabled: busy }"
    :ok-button-props="{ disabled: !selected.length }"
    ok-text="核对导入"
    cancel-text="取消"
    @ok="save"
  >
    <p>
      仅导入直连主机、端口及用户，使用系统
      OpenSSH。不执行配置命令，不导入私钥。缺少用户、代理等已跳过
      {{ count }} 项。
    </p>
    <div class="imports">
      <label v-for="r in rows" :key="r.name"
        ><input
          type="checkbox"
          v-model="r.chosen"
          :disabled="busy || r.duplicate"
        />
        {{ mask(r.name + " · " + r.user + "@" + r.host) }}:{{ r.port }}
        {{ r.duplicate ? "已存在" : "" }}</label
      >
    </div>
  </AModal>
</template>
<style scoped>
.imports {
  display: grid;
  gap: var(--pad);
  overflow: auto;
  max-height: 50vh;
}
</style>
