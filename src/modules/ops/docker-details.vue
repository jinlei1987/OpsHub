<script setup lang="ts">
import { useWorkspace } from "../../stores/workspace";
import { matchesDatabase } from "./docker-links";
import DockerPort from "./docker-port.vue";
import { useOps, type Asset } from "../../stores/ops";
import { computed } from "vue";
import { Cable, FolderOpen, Network } from "lucide-vue-next";
import { mask } from "../../api/privacy";

interface Port {
  target: string;
  host?: string;
  port?: string;
  mode: "exposed" | "configured" | "published";
}
export interface Details {
  driver?: string;
  maxSize?: string;
  maxFile?: string;
  logBytes?: number;
  ports: Port[];
  mounts: { kind: string; source: string; target: string; writable: boolean }[];
  networks: { name: string; ipv4: string; ipv6: string; gateway: string }[];
}
const hub = useOps();
const props = defineProps<{
  details: Details;
  asset: Asset;
  container: string;
}>();
const ws = useWorkspace();
const host = computed(() =>
  props.asset.via
    ? hub.assets.find(
        (a) =>
          a.kind === "ssh" &&
          a.id === props.asset.via &&
          a.env === props.asset.env,
      )?.name
    : "本机",
);
const databases = computed(() =>
  ws.saved.filter((c) =>
    props.details.ports.some((p) =>
      matchesDatabase(props.asset, p, c, hub.owner(c.id)),
    ),
  ),
);
function address(p: Port) {
  if (p.mode === "exposed") return "—";
  const host = p.host?.includes(":") ? "[" + p.host + "]" : p.host;
  return (host || "默认地址") + ":" + (p.port || "动态分配");
}
const sections = computed(() => [
  {
    title: "端口映射",
    icon: Cable,
    headers: ["宿主机", "容器端口", "发布状态", "快捷访问"],
    rows: props.details.ports.map((p) => [
      address(p),
      p.target,
      { exposed: "未发布", configured: "仅配置", published: "已发布" }[p.mode],
    ]),
  },
  {
    title: "挂载",
    icon: FolderOpen,
    headers: ["来源", "容器路径", "类型 / 权限"],
    rows: props.details.mounts.map((m) => [
      m.source || "—",
      m.target,
      m.kind + " · " + (m.writable ? "读写" : "只读"),
    ]),
  },
  {
    title: "网络",
    icon: Network,
    headers: ["网络名称", "IP 地址", "网关"],
    rows: props.details.networks.map((n) => [
      n.name,
      [n.ipv4, n.ipv6].filter(Boolean).join(" · ") || "—",
      n.gateway || "—",
    ]),
  },
]);
</script>
<template>
  <section class="docker-details">
    <strong>服务依赖关系</strong>
    <div class="op-line">
      <b>{{ mask(host || "未核实主机") }}</b> → {{ mask(asset.name) }} →
      <code>{{ container.slice(0, 12) }}</code>
      <span v-for="db in databases" :key="db.id"
        >← {{ mask(db.profile.name) }} · {{ db.profile.port }}</span
      >
    </div>
    <small>箭头显示托管关系和发布端口匹配。应用依赖见 Compose 拓扑。</small>
  </section>
  <section v-if="details.driver" class="docker-details">
    <strong>日志空间 · {{ mask(details.driver) }}</strong>
    <p>
      当前文件
      {{
        details.logBytes == null
          ? "不可读（虚拟机、路径或权限限制）"
          : (details.logBytes / 1048576).toFixed(2) + " MiB"
      }}
      · 轮转上限 {{ details.maxSize || "未显式配置" }} · 文件数
      {{ details.maxFile || "未显式配置" }}
    </p>
    <small>不含轮转归档。未显式配置时请核对引擎默认值。</small>
  </section>
  <section
    class="docker-details"
    v-for="section in sections"
    :key="section.title"
  >
    <h3 class="op-line">
      <component :is="section.icon" />{{ section.title }}
      <small>{{ section.rows.length }}</small>
    </h3>
    <table v-if="section.rows.length" :aria-label="section.title">
      <thead>
        <tr>
          <th v-for="label in section.headers" :key="label">{{ label }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(row, i) in section.rows" :key="i">
          <td v-for="(cell, j) in row" :key="j">{{ mask(cell) }}</td>
          <td
            v-if="
              section.title === '挂载' &&
              asset.via &&
              details.mounts[i].kind === 'bind' &&
              details.mounts[i].source.startsWith('/')
            "
          >
            <button @click="hub.openMount(asset, details.mounts[i].source)">
              SSH 文件管理
            </button>
          </td>
          <td v-if="section.title === '端口映射'">
            <DockerPort
              :key="container + row.join()"
              :asset="asset"
              :container="container"
              :port="details.ports[i]"
            />
          </td>
        </tr>
      </tbody>
    </table>
    <div class="ops-note" v-else>暂无{{ section.title }}</div>
  </section>
</template>
<style scoped>
.docker-details {
  margin-bottom: var(--xl);
}
h3 {
  font-size: var(--font);
  margin: 0 0 var(--gap);
}
svg {
  color: var(--accent);
}
table {
  width: 100%;
  border-spacing: 0;
  table-layout: fixed;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  overflow: hidden;
  font-size: var(--small);
}
th,
td {
  padding: var(--gap) var(--pad);
  overflow-wrap: anywhere;
  text-align: left;
}
th {
  background: var(--wash);
  color: var(--secondary);
  font-weight: 500;
}
td {
  border-top: 1px solid var(--grid);
  font-family: var(--mono);
}
</style>
