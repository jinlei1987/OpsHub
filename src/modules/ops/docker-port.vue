<script setup lang="ts">
import { computed, ref } from "vue";
import { message } from "ant-design-vue";
import { useWorkspace } from "../../stores/workspace";
import { mask } from "../../api/privacy";
import { useOps, type Asset } from "../../stores/ops";
import { api, type Kind } from "../../api/client";
import { request, preview } from "./docker-client";
import type { Details } from "./docker-details.vue";
const props = defineProps<{
  asset: Asset;
  container: string;
  port: Details["ports"][number];
}>();
const hub = useOps(),
  busy = ref(false),
  link = ref("");
import { defaults, matchesDatabase, published } from "./docker-links";
const supported = computed(() => published(props.port));
const ws = useWorkspace();
const linked = computed(() =>
  ws.saved.filter((c) =>
    matchesDatabase(props.asset, props.port, c, hub.owner(c.id)),
  ),
);
const db = ref<Kind>(defaults[props.port.target.split("/")[0]] || "mysql");
const tls = ref(/^443\/|^8443\//.test(props.port.target));
type Forward = { host: string; port: number; local: number };
async function connect(
  action: "web" | "db" | "tunnel" | "existing",
  id?: string,
) {
  if (!supported.value || busy.value) return;
  const { asset, container, port: p } = props;
  const port = Number(p.port),
    host = "127.0.0.1",
    via = asset.via;
  busy.value = true;
  try {
    if (
      action !== "db" &&
      action !== "existing" &&
      !(await preview(
        action === "web" ? "打开网页" : "开启本机转发",
        asset.name +
          " · " +
          p.target +
          " → " +
          host +
          ":" +
          port +
          (via ? "\n复用已连接的 SSH 终端，转发随终端断开。" : ""),
      ))
    )
      return;
    const current = await request<Details>(asset.id, "details", container);
    if (
      hub.project !== asset.project ||
      props.container !== container ||
      !current.ports.some(
        (row) =>
          row.mode === "published" &&
          row.host === p.host &&
          row.port === p.port &&
          row.target === p.target,
      )
    )
      throw Error("端口映射或项目已变化，请刷新");
    if (action === "existing") {
      const existing = linked.value.find((c) => c.id === id);
      if (!existing) throw Error("连接归属或端口已变化，请刷新");
      if (ws.catalogs[existing.id]) ws.create(existing.id);
      else await ws.connect(existing, true);
      return;
    }
    if (action === "db") {
      hub.databaseLink = { asset: asset.id, port, kind: db.value };
      return;
    }
    let local = port;
    if (via) {
      const a = hub.assets.find(
        (a) => a.id === via && a.kind === "ssh" && a.env === asset.env,
      );
      const session = hub.shells.find((s) => s.assetId === a?.id)?.session;
      if (!session)
        throw Error("请先双击该引擎对应的 SSH 主机，建立终端后再试");
      const forward = async (action: string) =>
        (
          await api<Forward[]>("ssh_host", {
            session,
            action,
            unit: action === "forwardOpen" ? JSON.stringify([host, port]) : "",
          })
        ).find((r) => r.host === host && r.port === port);
      const entry =
        (await forward("forwardList")) ?? (await forward("forwardOpen"));
      if (!entry) throw Error("未找到转发");
      local = entry.local;
    }
    link.value = host + ":" + local;
    if (action === "web")
      await api("open_loopback", { port: local, tls: tls.value });
  } catch (e) {
    message.error(String(e));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div v-if="supported" class="op-line">
    <select v-model="db" aria-label="数据库类型">
      <option v-for="kind in defaults" :key="kind" :value="kind">
        {{ kind }}
      </option>
    </select>
    <button :disabled="busy" @click="connect('db')">添加连接</button>
    <button v-if="asset.via" :disabled="busy" @click="connect('tunnel')">
      SSH 转发
    </button>
    <label><input type="checkbox" v-model="tls" />HTTPS</label>
    <button :disabled="busy" @click="connect('web')">打开网页</button>
    <code v-if="link">{{ link }}</code>
  </div>
  <button
    v-for="c in linked"
    :key="c.id"
    :disabled="busy"
    title="复核端口并打开已有数据库连接"
    @click="connect('existing', c.id)"
  >
    打开 {{ mask(c.profile.name) }}
  </button>
</template>
<style scoped>
.op-line {
  flex-wrap: wrap;
}
button {
  color: var(--accent);
}
</style>
