<script setup lang="ts">
import { ref, onMounted, computed, watch } from "vue";
import {
  Modal,
  Modal as AModal,
  Input as AInput,
  InputNumber as AInputNumber,
} from "ant-design-vue";
import { api } from "../../api/client";
import { useOps } from "../../stores/ops";
import { mask } from "../../api/privacy";
import { copyText } from "../../api/clipboard";
type Forward = { id: string; host: string; port: number; local: number };
const props = defineProps<{ session: string; target: string }>();
const rows = ref<Forward[]>([]),
  host = ref("127.0.0.1"),
  port = ref<number>(),
  busy = ref(false),
  err = ref(""),
  plan = ref<Forward>();
async function run() {
  if (busy.value) return;
  const p = plan.value;
  plan.value = undefined;
  busy.value = true;
  err.value = "";
  try {
    rows.value = await api<Forward[]>("ssh_host", {
      session: props.session,
      action: !p ? "forwardList" : p.id ? "forwardClose" : "forwardOpen",
      unit: p ? p.id || JSON.stringify([p.host, p.port]) : "",
    });
  } catch (e) {
    err.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
const hub = useOps();
const key = computed(() => {
  const a = hub.state.assets.find(
    (a) =>
      a.id === hub.shells.find((s) => s.session === props.session)?.assetId,
  );
  return a ? ["ssh-forward-v1", a.project, a.env, a.id].join(":") : "";
});
type Saved = Pick<Forward, "host" | "port">;
const saved = ref<Saved[]>([]),
  ready = ref(false);
let last: string | null = null;
async function restore() {
  const storage = key.value;
  plan.value = undefined;
  ready.value = false;
  saved.value = [];
  if (!storage) return;
  try {
    const value = localStorage.getItem(storage);
    if (value) {
      const bytes = await api<number[]>("ssh_book", {
        session: props.session,
        seal: false,
        data: JSON.parse(value),
      });
      const data = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes)));
      if (key.value !== storage) return;
      if (data.key !== storage || !Array.isArray(data.saved)) throw Error();
      saved.value = data.saved;
    }
    last = value;
    ready.value = true;
  } catch {
    err.value = "方案无法解密，已保留原件";
  }
}
async function persist(next: Saved[]) {
  const storage = key.value;
  if (!ready.value || !storage || busy.value) return;
  busy.value = true;
  try {
    const data = Array.from(
      new TextEncoder().encode(JSON.stringify({ key: storage, saved: next })),
    );
    const value = JSON.stringify(
      await api<number[]>("ssh_book", {
        session: props.session,
        seal: true,
        data,
      }),
    );
    if (key.value !== storage || localStorage.getItem(storage) !== last) {
      await restore();
      err.value = "方案已变化，请重新操作";
      return;
    }
    localStorage.setItem(storage, value);
    last = value;
    saved.value = next;
    err.value = "";
  } catch {
    err.value = "保存失败，原方案保留";
  } finally {
    busy.value = false;
  }
}
function save() {
  const h = host.value.trim(),
    p = port.value;
  if (
    !p ||
    !Number.isInteger(p) ||
    p < 1 ||
    p > 65535 ||
    h.length > 253 ||
    h
      .split(".")
      .some((label) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label))
  ) {
    err.value = "请填写有效的目标地址与端口";
    return;
  }
  if (saved.value.some((v) => v.host === h && v.port === p)) {
    err.value = "该方案已保存";
    return;
  }
  void persist([...saved.value, { host: h, port: p }]);
}
function remove(r: Saved) {
  Modal.confirm({
    title: "移除本机转发方案？",
    content: mask(r.host) + ":" + r.port + "，不停止已开启的转发。",
    okText: "移除",
    cancelText: "取消",
    onOk: () => persist(saved.value.filter((v) => v !== r)),
  });
}
watch(key, restore, { immediate: true });
onMounted(run);
</script>
<template>
  <section aria-label="端口转发">
    <header class="op-line">
      <b>本机端口转发</b>{{ mask(target) }}<span class="spacer" /><button
        @click="run"
        :disabled="busy"
      >
        刷新
      </button>
    </header>
    <p>
      目标地址由服务器访问。本机仅监听 127.0.0.1，端口自动分配，终端断开时释放。
    </p>
    <div class="op-line">
      <a-input v-model:value="host" placeholder="目标主机" /><a-input-number
        v-model:value="port"
        :min="1"
        :max="65535"
        placeholder="目标端口"
      />
      <button
        :disabled="busy || !host.trim() || !port || !Number.isInteger(port)"
        @click="plan = { host: host.trim(), port: port!, id: '', local: 0 }"
      >
        新建转发
      </button>
      <button :disabled="!ready || busy" @click="save">保存方案</button>
    </div>
    <div class="op-line" v-for="r in saved" :key="r.host + ':' + r.port">
      <span>已保存</span><code>{{ mask(r.host) }}:{{ r.port }}</code>
      <button :disabled="busy" @click="plan = { ...r, id: '', local: 0 }">
        使用方案
      </button>
      <button :disabled="busy" @click="remove(r)">移除方案</button>
    </div>
    <p v-if="err" role="alert">{{ err }}</p>
    <p v-if="busy">正在处理…</p>
    <div class="op-line" v-for="r in rows" :key="r.id">
      <code>127.0.0.1:{{ r.local }} → {{ mask(r.host) }}:{{ r.port }}</code
      ><button @click="copyText('127.0.0.1:' + r.local)">复制本机地址</button
      ><button :disabled="busy" @click="plan = r">停止转发</button>
    </div>
    <a-modal
      :open="!!plan"
      title="确认端口转发"
      :ok-text="plan?.id ? '确认停止' : '确认开启'"
      cancel-text="取消"
      @ok="run"
      @cancel="plan = undefined"
      ><p v-if="plan">
        127.0.0.1:{{ plan.local || "自动分配" }} → {{ mask(target) }} →
        {{ mask(plan.host) }}:{{ plan.port }}
      </p>
      {{
        plan?.id ? "现有连接将中断。" : "本机其他进程也能访问此端口。"
      }}</a-modal
    >
  </section>
</template>
<style scoped>
section {
  padding: var(--pad);
  height: 100%;
  overflow: auto;
}
.op-line {
  padding-block: var(--gap);
}
.ant-input {
  max-width: var(--op-input);
}
p {
  color: var(--secondary);
}
[role="alert"] {
  color: var(--red);
}
button {
  color: var(--accent);
}
</style>
