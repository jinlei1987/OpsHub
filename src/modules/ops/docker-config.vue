<script setup lang="ts">
import type { Stats } from "./docker-metrics";
import { ref, onMounted } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  InputPassword as AInputPassword,
} from "ant-design-vue";
import { type Container, request, preview, scrub } from "./docker-client";
const props = defineProps<{
  cloning: boolean;
  assetId: string;
  current: Container;
  target: string;
}>();
const emit = defineEmits<{
  close: [];
  busy: [v: boolean];
  updated: [id: string, notice: string];
}>();
type Form = {
  nano?: number;
  memory?: number;
  base: string;
  restart: string;
  ports: [string, number, number, string][];
  mounts: { kind: string; path: string; readonly: boolean }[];
  keys: string[];
};
type Summary = {
  restart: string;
  ports: string[];
  nano?: number;
  memory?: number;
  swap?: number;
};
const copyName = ref(props.current.name + "-copy"),
  cpu = ref(0),
  memory = ref(0),
  usage = ref("");
async function measure() {
  try {
    const out = await request<Stats>(props.assetId, "stats", props.current.id);
    usage.value = scrub(out.CPUPerc + " · " + out.MemUsage);
  } catch {
    usage.value = "用量暂不可用";
  }
}
const config = ref<Form>(),
  readOnly = ref<Record<string, boolean>>({}),
  vars = ref<{ key: string; value: string }[]>([]),
  busy = ref(false),
  error = ref("");
onMounted(async () => {
  try {
    config.value = await request<Form>(
      props.assetId,
      "configRead",
      props.current.id,
    );
    const c = config.value;
    cpu.value = (c.nano || 0) / 1e9;
    memory.value = (c.memory || 0) / 1048576;
    if (props.cloning) {
      c.restart = "no";
      for (const m of c.mounts)
        if (!m.readonly && m.kind !== "tmpfs") readOnly.value[m.path] = true;
    }
  } catch (e) {
    error.value = scrub(String(e));
  }
});
async function save() {
  const c = config.value;
  if (!c || busy.value) return;
  error.value = "";
  const variables = Object.fromEntries(vars.value.map((v) => [v.key, v.value]));
  if (Object.keys(variables).length !== vars.value.length) {
    error.value = "变量名不能重复";
    return;
  }
  if (
    typeof memory.value !== "number" ||
    typeof cpu.value !== "number" ||
    (memory.value !== (c.memory || 0) / 1048576 &&
      !Number.isInteger(memory.value)) ||
    (cpu.value !== (c.nano || 0) / 1e9 &&
      Math.round(cpu.value * 1000) / 1000 !== cpu.value) ||
    cpu.value < 0 ||
    memory.value < 0
  )
    return void (error.value = "请使用非负整数 MiB 和最多三位小数的 CPU 核数");
  const options = {
    service: props.cloning ? copyName.value : "",
    name: props.current.name,
    text: JSON.stringify({
      base: c.base,
      cpuMilli:
        cpu.value === (c.nano || 0) / 1e9
          ? undefined
          : Math.round(cpu.value * 1000),
      memoryMib:
        memory.value === (c.memory || 0) / 1048576 ? undefined : memory.value,
      ports: c.ports.map(([ip, outer, inner, proto]) => [
        ip,
        Number(outer),
        Number(inner),
        proto,
      ]),
      restart: c.restart,
      variables,
      readOnly: readOnly.value,
    }),
  };
  busy.value = true;
  emit("busy", true);
  try {
    const plan = await request<{
      revision: string;
      current: Summary;
      next: Summary;
      keys: string[];
      modes: Record<string, boolean>;
    }>(
      props.assetId,
      props.cloning ? "clonePreview" : "configPreview",
      props.current.id,
      options,
    );
    const describe = (s: Summary) =>
      s.restart +
      " · CPU " +
      (s.nano ? s.nano / 1e9 + " 核" : "不限") +
      " · 内存 " +
      (s.memory ? s.memory / 1048576 + " MiB" : "不限") +
      " · " +
      (s.ports.join("，") || "无端口映射");
    if (
      !(await preview(
        props.cloning ? "确认克隆到 " + copyName.value : "确认重建独立容器",
        [
          props.target + " / " + props.current.name,
          "原配置 " + describe(plan.current),
          "新配置 " + describe(plan.next),
          "变量变更 " + (plan.keys.join("、") || "无"),
          ...Object.entries(plan.modes).map(
            ([path, ro]) => path + " → " + (ro ? "只读" : "可写"),
          ),
          props.cloning
            ? "复制容器配置含环境变量，不复制可写层。共享只读挂载，创建后不自动启动。"
            : "将短暂停服，沿用原镜像。旧容器保留，卷内数据无法随容器回滚。",
        ].join("\n"),
      ))
    )
      return;
    const result = await request<{
      created: string;
      historyWarning?: boolean;
      cancelled?: boolean;
    }>(
      props.assetId,
      props.cloning ? "cloneApply" : "configApply",
      props.current.id,
      { ...options, revision: plan.revision },
    );
    if (result.cancelled) return;
    emit(
      "updated",
      result.created,
      props.cloning
        ? "已克隆，请核对配置后手动启动"
        : result.historyWarning
          ? "已重建，记录未更新"
          : "配置已更新，旧容器已保留",
    );
  } catch (e) {
    error.value = scrub(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
</script>
<template>
  <AModal
    open
    :title="(cloning ? '克隆容器 · ' : '编辑容器配置 · ') + scrub(current.name)"
    width="min(94vw,var(--op-chat))"
    ok-text="预览变更"
    cancel-text="取消"
    :confirm-loading="busy"
    :ok-button-props="{ disabled: !config }"
    :mask-closable="false"
    @cancel="!busy && emit('close')"
    @ok="save"
  >
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else-if="!config">正在核对原配置…</p>
    <fieldset v-if="config" :disabled="busy">
      <div class="op-line">
        <template v-if="cloning"
          >副本名称<AInput
            v-model:value="copyName"
            aria-label="副本名称"
          /><small>请更换主机端口。保留变量，挂载仅限只读。</small></template
        >
        重启策略<select v-model="config.restart">
          <option
            v-for="s in new Set([
              config.restart,
              'no',
              'always',
              'unless-stopped',
              'on-failure:0',
            ])"
            :key="s"
          >
            {{ s }}
          </option>
        </select>
      </div>
      <div class="op-line">
        <b>资源限制</b
        ><label
          >CPU 核
          <input type="number" v-model.number="cpu" min="0" step="0.001"
        /></label>
        <label
          >内存 MiB
          <input type="number" v-model.number="memory" min="0" /></label
        ><small>0 表示不限制</small>
      </div>
      <div class="op-line">
        <button @click="measure">查看当前用量</button><small>{{ usage }}</small>
      </div>
      <div class="op-line">
        <b>端口映射</b> 监听 IP / 主机端口 / 容器端口 / 协议
        <button @click="config.ports.push(['127.0.0.1', 8080, 80, 'tcp'])">
          ＋ 添加
        </button>
      </div>
      <div class="op-line" v-for="(p, i) in config.ports" :key="i">
        <AInput v-model:value="p[0]" placeholder="全部地址" /><AInput
          v-model:value.number="p[1]"
          type="number"
          aria-label="主机端口"
        /><AInput
          v-model:value.number="p[2]"
          type="number"
          aria-label="容器端口"
        /><select v-model="p[3]">
          <option>tcp</option>
          <option>udp</option></select
        ><button @click="config.ports.splice(i, 1)">移除</button>
      </div>
      <b>挂载权限</b>
      <div v-for="m in config.mounts" :key="m.path" class="op-line">
        {{ m.kind }} · {{ scrub(m.path) }}
        <label
          ><input
            type="checkbox"
            :checked="readOnly[m.path] ?? m.readonly"
            :disabled="
              cloning ||
              (m.kind !== 'volume' && (m.kind !== 'bind' || m.readonly))
            "
            @change="
              readOnly[m.path] === undefined
                ? (readOnly[m.path] = !m.readonly)
                : delete readOnly[m.path]
            "
          />只读</label
        >
      </div>
      <div class="op-line">
        <b>环境变量</b> 未填写的变量保留原值<button
          @click="vars.push({ key: '', value: '' })"
        >
          ＋ 新增或替换
        </button>
      </div>
      <small>{{ config.keys.map(scrub).join(" · ") }}</small>
      <div class="op-line" v-for="(v, i) in vars" :key="i">
        <AInput v-model:value="v.key" placeholder="变量名" /><AInputPassword
          v-model:value="v.value"
          :visibility-toggle="false"
          autocomplete="new-password"
          placeholder="新值，留空将设为空串"
        /><button @click="vars.splice(i, 1)">撤销</button>
      </div>
    </fieldset>
  </AModal>
</template>
<style scoped>
fieldset {
  border: 0;
  min-width: 0;
  padding: 0;
  overflow-wrap: anywhere;
}
.op-line {
  margin-block: var(--pad);
}
button {
  color: var(--accent);
}
[role="alert"] {
  color: var(--red);
}
</style>
