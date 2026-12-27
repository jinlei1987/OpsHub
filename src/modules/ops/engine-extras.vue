<script setup lang="ts">
import { ref, computed, watch, onBeforeUnmount } from "vue";
import { Modal as AModal, message } from "ant-design-vue";
import { useMonitoring } from "../../stores/monitoring";
import { useOps, type Asset } from "../../stores/ops";
import { request, scrub, type Container } from "./docker-client";
import { unlocked } from "../../api/project-access";
const props = defineProps<{
  asset: Asset;
  current?: Container;
  containers: Container[];
}>();
const monitor = useMonitoring(),
  hub = useOps(),
  open = ref(false),
  dest = ref(""),
  other = ref(""),
  list = ref<Container[]>([]),
  busy = ref(false),
  diff = ref<string[][]>([]);
const peers = computed(() =>
  hub.assets.filter(
    (a) =>
      a.kind === "docker" &&
      a.project === props.asset.project &&
      a.env === props.asset.env &&
      a.via !== props.asset.via,
  ),
);
watch(dest, () => {
  list.value = [];
  other.value = "";
});
watch([dest, other, () => props.current?.id], () => (diff.value = []));
async function compare() {
  busy.value = true;
  diff.value = [];
  const id = props.current?.id,
    peer = dest.value,
    selected = other.value;
  try {
    if (!selected) {
      const result = await request<{ containers: Container[] }>(peer, "list");
      if (dest.value === peer) list.value = result.containers;
      return;
    }
    const [a, b] = await Promise.all(
      [
        [props.asset.id, id],
        [peer, selected],
      ].map(([engine, c]) =>
        request<Record<string, unknown>>(engine!, "compareConfig", c),
      ),
    );
    if (
      id === props.current?.id &&
      peer === dest.value &&
      selected === other.value
    )
      diff.value = ["image", "ports", "mounts"].map((k) => [
        k,
        scrub(JSON.stringify(a[k])),
        scrub(JSON.stringify(b[k])),
      ]);
  } catch (e) {
    message.error(scrub(String(e)));
  } finally {
    busy.value = false;
  }
}
const enabled = ref(false),
  desktop = ref(false),
  cpu = ref(85),
  mem = ref(85),
  restarts = ref(3),
  alerts = ref<string[]>([]),
  last = ref("");
let timer: ReturnType<typeof setTimeout>,
  generation = 0;
const history = ref<{ time: string; label: string; status: string }[]>([]),
  muteUntil = ref(0);
let seen = new Map<string, string>();
function entry(label: string, status: string) {
  monitor.notice(
    props.asset.project,
    props.asset,
    label + " · " + status,
    status === "触发",
  );
  history.value.unshift({ time: new Date().toLocaleString(), label, status });
  history.value.length = Math.min(history.value.length, 150);
}

async function poll(n: number) {
  if (n !== generation) return;
  try {
    const [events, usage] = await Promise.all(
      ["eventWindow", "usageSnapshot"].map((a) =>
        request<string[][]>(props.asset.id, a),
      ),
    );
    if (n !== generation) return;
    const current = new Map<string, string>(),
      fresh: string[] = [];
    const rows: string[] = [];
    for (const c of props.containers) {
      const ev = events.filter((r) => r[1] === c.id),
        s = usage.find((r) => r[0] === c.id);
      const cause: string[] = [];
      if (ev.some((r) => r[2] === "oom")) cause.push("OOM");
      if (
        Math.max(
          ...["restart", "start"].map(
            (k) => ev.filter((r) => r[2] === k).length,
          ),
        ) >= restarts.value
      )
        cause.push("频繁启动");
      if (s && parseFloat(s[1]) >= cpu.value) cause.push("CPU 超限");
      if (s && parseFloat(s[2]) >= mem.value) cause.push("内存超限");
      for (const type of ["OOM", "频繁启动", "CPU 超限", "内存超限"]) {
        const key = c.id + "/" + type,
          label = scrub(c.name + " · " + type);
        const missing =
          type === "CPU 超限"
            ? !Number.isFinite(parseFloat(s?.[1] || ""))
            : type === "内存超限" && !Number.isFinite(parseFloat(s?.[2] || ""));
        if (cause.includes(type)) {
          current.set(key, label);
          if (!seen.has(key)) {
            entry(label, "触发");
            fresh.push(label);
          }
        } else if (seen.has(key)) {
          if (missing) {
            current.set(key, label);
            cause.push(type + "（待采样）");
          } else
            entry(
              label,
              type === "OOM" || type === "频繁启动" ? "已移出时间窗" : "已恢复",
            );
        }
      }
      if (cause.length) rows.push(scrub(c.name + " · " + cause.join("、")));
    }
    for (const [key, label] of seen)
      if (!props.containers.some((c) => key.startsWith(c.id + "/")))
        entry(label, "已移出列表");

    if (fresh.length && Date.now() >= muteUntil.value) {
      message.warning("Docker 告警 · " + fresh.join(" / "));
      if (
        desktop.value &&
        "Notification" in window &&
        Notification.permission === "granted"
      ) {
        try {
          new Notification("OpsHub · Docker", { body: fresh.join(" / ") });
        } catch {
          desktop.value = false;
          message.info("系统通知不可用，继续在应用内提醒");
        }
      }
    }
    alerts.value = rows;
    seen = current;
    last.value = new Date().toLocaleTimeString();
  } catch (e) {
    if (n === generation) last.value = scrub(String(e));
  } finally {
    if (n === generation) timer = setTimeout(() => poll(n), 30000);
  }
}
function stop() {
  clearTimeout(timer);
  generation++;
  seen.clear();
}
watch(enabled, (v) => {
  stop();
  alerts.value = [];
  if (v) {
    if (!(
      cpu.value > 0 &&
      mem.value > 0 &&
      mem.value <= 100 &&
      Number.isInteger(restarts.value) &&
      restarts.value > 0
    )) {
      enabled.value = false;
      message.warning("请核对阈值");
      return;
    }
    void poll(generation);
  }
});
watch(
  () => unlocked.has(props.asset.project),
  (v) => {
    if (!v) {
      history.value = [];
      muteUntil.value = 0;
      enabled.value = false;
      open.value = false;
      alerts.value = [];
      diff.value = [];
      list.value = [];
      dest.value = other.value = last.value = "";
    }
  },
);
onBeforeUnmount(stop);
async function notify() {
  try {
    if (
      "Notification" in window &&
      (await Notification.requestPermission()) === "granted"
    ) {
      desktop.value = true;
      return;
    }
  } catch {
    // 部分 WebView 公开 Notification 对象但禁止发起授权。
  }
  desktop.value = false;
  message.warning("桌面通知不可用，将使用应用内提示");
}
</script>
<template>
  <button @click="open = true">
    配置对比与告警 {{ enabled ? "· " + alerts.length : "" }}
  </button>
  <a-modal
    v-model:open="open"
    title="容器对比与告警"
    :footer="null"
    width="min(90vw,60rem)"
  >
    <div class="op-line limits">
      {{ current?.name || "请选择容器" }} →
      <select v-model="dest" :disabled="busy">
        <option value="">同环境其他引擎</option>
        <option v-for="a in peers" :key="a.id" :value="a.id">
          {{ a.name }}
        </option>
      </select>
      <select v-if="list.length" :disabled="busy" v-model="other">
        <option value="">选择容器</option>
        <option v-for="c in list" :key="c.id" :value="c.id">
          {{ c.name }}
        </option>
      </select>
      <button :disabled="busy || !dest || !current" @click="compare">
        {{ other ? "对比配置" : "加载容器" }}
      </button>
    </div>
    <table style="overflow-wrap: anywhere; table-layout: fixed; width: 100%">
      <tbody>
        <tr v-for="r in diff" :key="r[0]">
          <th>{{ r[0] }} · {{ r[1] === r[2] ? "一致" : "不同" }}</th>
          <td>{{ r[1] }}</td>
          <td>{{ r[2] }}</td>
        </tr>
      </tbody>
    </table>
    <p>
      当前引擎每 30 秒检查已列出的前 256 个运行容器，统计近 5 分钟启动和 OOM
      事件。关闭引擎标签后停止。
    </p>
    <div class="op-line limits">
      <label
        >CPU %
        <input
          :disabled="enabled"
          class="limit"
          type="number"
          min="1"
          v-model.number="cpu" /></label
      ><label
        >内存 %
        <input
          :disabled="enabled"
          class="limit"
          type="number"
          min="1"
          max="100"
          v-model.number="mem"
      /></label>
      <label
        >启动次数
        <input
          :disabled="enabled"
          class="limit"
          type="number"
          min="1"
          v-model.number="restarts"
      /></label>
    </div>
    <h3>告警中心</h3>
    <div class="op-line">
      <button @click="muteUntil = Date.now() + 1800000">静音 30 分钟</button
      ><button v-if="muteUntil > Date.now()" @click="muteUntil = 0">
        取消静音 · 至 {{ new Date(muteUntil).toLocaleTimeString() }}
      </button>
    </div>
    <label><input type="checkbox" v-model="enabled" />启用告警</label
    ><button @click="desktop ? (desktop = false) : notify()">
      {{ desktop ? "关闭桌面通知" : "授权桌面通知" }}
    </button>
    {{ last }}
    <p v-for="a in alerts" :key="a">{{ a }}</p>
    <details v-if="history.length">
      <summary>本次引擎会话 · 告警历史 {{ history.length }}</summary>
      <p v-for="(item, i) in history" :key="i">
        {{ item.time }} · {{ item.status }} · {{ item.label }}
      </p>
    </details>
  </a-modal>
</template>
<style scoped>
.limits {
  flex-wrap: wrap;
  margin-block: var(--lg);
}
.limit {
  width: var(--op-preview);
  padding: var(--sm);
  color: var(--ink);
  background: var(--wash);
  border: 1px solid var(--line);
  border-radius: var(--radius);
}
td,
th {
  border-bottom: 1px solid var(--line);
  padding: var(--gap);
  text-align: left;
}
</style>
