<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  Boxes,
  RefreshCw,
  Play,
  Square,
  RotateCw,
  ScrollText,
  Activity,
  Stethoscope,
  PieChart,
  Warehouse,
  Loader2,
  ChevronDown,
  ChevronRight,
  Copy,
  Network,
  Container as ContainerIcon,
  ListFilter,
} from "lucide-vue-next";

import { mask } from "../../api/privacy";
import { copyText } from "../../api/clipboard";
import { useOps, type Asset } from "../../stores/ops";
import ComposeScale from "./compose-scale.vue";
import DockerDaily from "./docker-daily.vue";
import DockerDetails, { type Details } from "./docker-details.vue";
import DockerStreams from "./docker-streams.vue";
import DockerLogs from "./docker-logs.vue";

import {
  Modal as AModal,
  InputPassword as AInputPassword,
  Checkbox as ACheckbox,
} from "ant-design-vue";
import {
  Plus,
  FolderOpen,
  TerminalSquare,
  Layers,
  HardDrive,
  FileCode2,
  Settings2,
  History,
} from "lucide-vue-next";
import {
  scrub,
  extendLogs,
  logCursor,
  preview,
  request,
  type Container,
  type Reply,
} from "./docker-client";
import DockerStats from "./docker-stats.vue";
import { sample, type Sample, type Stats } from "./docker-metrics";
import DockerDiagnosis from "./docker-diagnosis.vue";
import { type Observation, states as stateLabels } from "./docker-observation";

import DockerHistory, { type ReleaseRecord } from "./docker-history.vue";
import DockerConfig from "./docker-config.vue";
import EngineExtras from "./engine-extras.vue";
import DockerWatch from "./docker-watch.vue";
import DockerRelease from "./docker-release.vue";
import DockerRegistry from "./docker-registry.vue";
import DockerDisk from "./docker-disk.vue";
import DockerTools from "./docker-tools.vue";
import TerminalPane from "./TerminalPane.vue";
const pages = [
  ["containers", "容器", ContainerIcon],
  ["images", "镜像", Layers],
  ["projects", "Compose", FileCode2],
  ["streams", "日志中心", ScrollText],
  ["networks", "网络", Network],
  ["disk", "空间分析", PieChart],
  ["registry", "镜像仓库", Warehouse],
  ["volumes", "存储卷", HardDrive],
  ["watch", "事件与更新", Activity],
  ["releases", "发布记录", History],
] as const;
type Page = (typeof pages)[number][0] | "files" | "create" | "rebuild";
const section = ref<Page>("containers"),
  working = ref(false),
  cloning = ref(false),
  configOpen = ref(false),
  releaseOpen = ref(false),
  rollbackEntry = ref<ReleaseRecord>(),
  checked = ref<string[]>([]),
  report = ref<Reply["results"]>(),
  streamIds = ref<string[]>([]),
  batching = ref(false);
const shell = ref(""),
  password = ref(""),
  prompt = ref(false),
  paused = ref(false);
const terminalKey = ref(0);
const host = computed(() =>
  hub.state.assets.find((a) => a.id === props.asset.via),
);
const selectedRows = computed(() =>
  containers.value.filter((r) => checked.value.includes(r.id)),
);
const actions = [
  ["batchStart", "批量启动"],
  ["batchStop", "批量停止"],
  ["batchRestart", "批量重启"],
  ["batchLogs", "合并日志"],
];
const controls = [
  { action: "start", label: "启动", icon: Play, states: ["exited", "created"] },
  { action: "stop", label: "停止", icon: Square, states: ["running"] },
  { action: "restart", label: "重启", icon: RotateCw, states: ["running"] },
] as const;
const views = [
  { action: "details", label: "容器详情", icon: Network },
  { action: "diagnose", label: "异常诊断", icon: Stethoscope },
  { action: "stats", label: "资源用量", icon: Activity },
  { action: "logs", label: "最近 200 行日志", icon: ScrollText },
] as const;
type Panel = (typeof views)[number]["action"];
type Read = Panel | "list";
type Action = Read | (typeof controls)[number]["action"];
const props = defineProps<{ asset: Asset; visible: boolean; tabKey: string }>();
const hub = useOps();
const containers = ref<Container[]>([]),
  selected = ref(""),
  pending = ref<Action>(),
  error = ref(""),
  retry = ref<Read>(),
  loaded = ref(false),
  search = ref(""),
  filter = ref(""),
  folded = ref(new Set<string>()),
  searchFolds = ref(new Set<string>());
const errorsOnly = ref(false),
  ruleScope = computed(() =>
    [props.asset.project, props.asset.env, props.asset.id].join("/"),
  );
async function abnormal() {
  await run("logs");
  if (panel.value === "logs") errorsOnly.value = true;
}
const logs = ref<string>(),
  history = ref<Record<string, Sample[]>>({}),
  diagnostic = ref<Observation>(),
  details = ref<Details>(),
  panel = ref<Panel>(),
  info = ref("");
const busy = computed(() => !!pending.value || working.value);
const stateNames = new Map(Object.entries(stateLabels));
function collect(id: string, data: Stats) {
  history.value[id] = sample(history.value[id] || [], data);
}
const states = computed(() => [
  ...new Set(containers.value.map((c) => c.state)),
]);
const current = computed(() =>
  containers.value.find((c) => c.id === selected.value),
);
const query = computed(() => search.value.trim().toLowerCase());
const collapsed = computed(() =>
  query.value || filter.value ? searchFolds.value : folded.value,
);
watch([query, filter], () => searchFolds.value.clear());
function toggle(key: string) {
  const set = collapsed.value;
  if (set.has(key)) set.delete(key);
  else set.add(key);
}
const groups = computed(() => {
  const map = new Map<string, Container[]>();
  for (const c of containers.value) {
    if (filter.value && filter.value !== c.state) continue;
    if (
      ![c.name, c.image, c.compose, c.id].some((s) =>
        s.toLowerCase().includes(query.value),
      )
    )
      continue;
    const key = c.compose || "独立容器";
    if (!map.has(key)) map.set(key, []);
    map.get(key)!.push(c);
  }
  return [...map.entries()];
});
const matchesSelection = computed(() =>
  groups.value.some(([, rows]) => rows.some((c) => c.id === selected.value)),
);
watch(matchesSelection, (matches) => {
  if (!matches) shell.value = "";
});
function clearPanel() {
  shell.value = "";
  paused.value = false;
  panel.value = undefined;
  errorsOnly.value = false;
  logs.value = undefined;
  diagnostic.value = undefined;
  details.value = undefined;
}
function select(id: string) {
  if (id === selected.value) return;
  selected.value = id;
  clearPanel();
  error.value = info.value = "";
  retry.value = undefined;
}
function call<T>(
  action: Action,
  container = "",
  options: object = {},
  secret?: string,
) {
  return request<T>(props.asset.id, action, container, options, secret);
}
function destination() {
  return [
    hub.caption(props.asset),
    hub.describe(props.asset),
    props.asset.env,
  ].join(" · ");
}
const terminalForm = ref(false),
  execShell = ref("/bin/sh"),
  execUser = ref(""),
  execDir = ref("");
async function independent() {
  const c = current.value;
  if (!c || busy.value) return;
  const config = {
    id: props.asset.id,
    container: c.id,
    name: c.name,
    shell: execShell.value,
    user: execUser.value.trim(),
    workdir: execDir.value.trim(),
  };
  if (
    (await preview(
      "打开独立终端",
      destination() +
        "\n" +
        mask(
          [
            c.name,
            config.shell,
            config.user || "默认用户",
            config.workdir || "默认目录",
          ].join(" · "),
        ) +
        "\n以所选用户权限执行命令。",
    )) &&
    current.value?.id === c.id &&
    props.visible
  ) {
    terminalForm.value = false;
    hub.openDockerShell(props.asset, config);
  }
}
async function terminal(cmd: string) {
  if (!current.value || busy.value) return;
  if (
    await preview(
      "进入容器终端",
      destination() +
        "\n" +
        current.value.name +
        " · " +
        cmd +
        "\n命令直接执行，退出面板将关闭终端。",
    )
  ) {
    clearPanel();
    terminalKey.value++;
    shell.value = cmd;
  }
}
function goto(next: Page) {
  if (busy.value) return;
  clearPanel();
  if (next === "streams")
    streamIds.value =
      batching.value && checked.value.length
        ? [...checked.value]
        : selected.value
          ? [selected.value]
          : [];
  section.value = next;
  error.value = info.value = "";
  retry.value = undefined;
}
async function updated(id?: string) {
  section.value = "containers";
  working.value = false;
  clearPanel();
  await run("list");
  if (id && !error.value) {
    const row = containers.value.find((c) => c.id === id);
    if (!row) {
      error.value = "目标容器已变化，请刷新列表";
      return;
    }
    batching.value = false;
    select(id);
    if (!matchesSelection.value) search.value = filter.value = "";
    collapsed.value.delete(row.compose || "独立容器");
  }
}
async function latestRelease() {
  const row = current.value;
  if (!row || busy.value) return;
  working.value = true;
  error.value = info.value = "";
  let entry: ReleaseRecord | undefined;
  try {
    const data = await request<{ rows: ReleaseRecord[] }>(
      props.asset.id,
      "releaseHistory",
      row.id,
    );
    entry = data.rows.find(
      (r) => r.created === row.id || r.container === row.id,
    );
  } catch (e) {
    error.value = scrub(String(e));
    return;
  } finally {
    working.value = false;
  }
  if (!props.visible || current.value?.id !== row.id) return;
  if (!entry) {
    info.value = "本机暂无该容器的发布记录";
    return;
  }
  if (
    entry.status === 1 &&
    entry.created === row.id &&
    entry.name === row.name
  ) {
    if (
      (await preview(
        "查看最近发布并预览回滚？",
        scrub(
          row.name +
            " · " +
            new Date(entry.time).toLocaleString() +
            "\n" +
            entry.before +
            " → " +
            entry.after,
        ),
      )) &&
      props.visible &&
      current.value?.id === row.id
    )
      await fromHistory(entry);
  } else
    info.value =
      "最近发布 " +
      new Date(entry.time).toLocaleString() +
      " · 无可核实的回滚目标，请核对发布记录";
}
async function fromHistory(entry: ReleaseRecord) {
  if (busy.value || !entry.created) return;
  await run("list");
  if (error.value) return;
  const row = containers.value.find(
    (c) => c.id === entry.created && c.name === entry.name,
  );
  if (!row) {
    error.value = "该记录对应的容器已被替换或改名，请检查最新发布记录";
    return;
  }
  select(row.id);
  rollbackEntry.value = entry;
  releaseOpen.value = true;
}
async function released(id: string, notice: string, failed = false) {
  releaseOpen.value = false;
  await updated(id);
  if (current.value?.id !== id) return;
  // 按旧镜像、容器 ID 或退出状态筛选时，切换后的版本可能被隐藏。
  if (!matchesSelection.value) {
    search.value = filter.value = "";
  }
  if (failed) error.value = notice;
  else info.value = notice;
}
async function batch(action: string, label: string) {
  if (!selectedRows.value.length || busy.value) return;
  if (action === "batchLogs") {
    goto("streams");
    return;
  }
  const rows = selectedRows.value.slice();
  working.value = true;
  report.value = undefined;

  error.value = "";
  try {
    if (
      !(await preview(
        label,
        destination() +
          "\n可能中断以下服务\n" +
          rows.map((c) => c.name + " · " + c.id.slice(0, 12)).join("\n"),
      ))
    )
      return;
    const result = await request(props.asset.id, action, "", {
      ids: rows.map((r) => r.id),
    });
    if (result.cancelled) return;
    report.value = result.results;
    working.value = false;
    await run("list");
  } catch (e) {
    error.value = scrub(String(e));
  } finally {
    working.value = false;
  }
}
watch(
  () =>
    [
      props.visible,
      section.value,
      panel.value,
      busy.value,
      paused.value,
      error.value,
      matchesSelection.value && !batching.value && !prompt.value,
    ] as const,
  ([visible, page, view, busy, hold, failure, matches], _, cleanup) => {
    if (
      !visible ||
      page !== "containers" ||
      busy ||
      failure ||
      !matches ||
      !(view === "logs" || view === "stats") ||
      hold
    )
      return;
    // 后台采样不锁定工具栏。切换目标、暂停或手动刷新时忽略迟到的响应。
    const id = selected.value;
    let active = true;
    const delay = view === "stats" ? 2000 : 1500;
    let timer = setTimeout(sample, delay);
    async function sample() {
      try {
        if (view === "stats") {
          const next = await call<Stats>("stats", id);
          if (active) collect(id, next);
        } else {
          const old = logs.value || "";
          const since = logCursor(old);
          const next = await call<{ logs: string }>("logs", id, { since });
          if (active) logs.value = extendLogs(old, scrub(next.logs));
        }
        if (active) timer = setTimeout(sample, delay);
      } catch (e) {
        if (active) error.value = scrub(String(e));
      }
    }
    cleanup(() => {
      active = false;
      clearTimeout(timer);
    });
  },
  { flush: "sync" },
);
async function run(action: Action) {
  if (busy.value) return;
  const id = selected.value;
  const change = controls.find((c) => c.action === action);
  if (action !== "list" && (!current.value || !matchesSelection.value)) return;
  if (
    change &&
    !(await preview(
      change.label + "容器",
      destination() +
        "\n" +
        current.value!.name +
        " · " +
        id.slice(0, 12) +
        "\n可能中断正在运行的服务。",
    ))
  )
    return;
  pending.value = action;
  error.value = info.value = "";
  retry.value = undefined;
  try {
    if (
      action === "logs" ||
      action === "stats" ||
      action === "diagnose" ||
      action === "details"
    ) {
      if (panel.value !== action) clearPanel();
      panel.value = action;
      retry.value = action;
      if (action === "logs") {
        const old = logs.value || "";
        const since = logCursor(old);
        const result = await call<{ logs: string }>(action, id, { since });
        logs.value = extendLogs(old, scrub(result.logs));
      } else if (action === "stats") collect(id, await call<Stats>(action, id));
      else if (action === "diagnose")
        diagnostic.value = await call<Observation>(action, id);
      else details.value = await call<Details>(action, id);
      return;
    }
    if (change) {
      if ((await call<{ cancelled?: boolean }>(action, id)).cancelled) return;
      info.value = change.label + "操作已执行";
      clearPanel();
    }
    // 即使变更成功后刷新失败，也只能重新加载列表，不能重放启停命令。
    pending.value = retry.value = "list";
    const before = current.value;
    const { containers: rows } = await call<{ containers: Container[] }>(
      "list",
      "",
      {},
      password.value,
    );
    checked.value = checked.value.filter((id) => rows.some((r) => r.id === id));
    const currentIds = new Set(rows.map((r) => r.id));
    for (const key of Object.keys(history.value))
      if (!currentIds.has(key)) delete history.value[key];
    containers.value = rows;
    hub.containerIndex[props.asset.id] = rows.map(({ id, name }) => ({
      id,
      name,
    }));
    loaded.value = true;
    if (!states.value.includes(filter.value)) filter.value = "";
    if (!current.value) select(rows[0]?.id || "");
    else if (before?.state !== current.value.state) clearPanel();
  } catch (e) {
    if (
      /请输入 SSH 密码|私钥.*口令|项目凭据不可用|SSH 认证失败/.test(
        String(e),
      ) &&
      host.value?.ssh
    )
      prompt.value = true;
    error.value = scrub(String(e));
    if (!retry.value) retry.value = "list";
  } finally {
    password.value = "";
    pending.value = undefined;
  }
}
const progress = computed(() => {
  switch (pending.value) {
    case "list":
      return loaded.value ? "正在刷新容器" : "正在连接 Docker 并读取容器";
    case "logs":
      return "正在读取最近 200 行日志";
    case "details":
      return "正在读取端口、挂载和网络";
    case "diagnose":
      return "正在核对容器状态";
    case "stats":
      return "正在采集资源用量";
    default:
      return pending.value
        ? "正在处理" +
            controls.find((c) => c.action === pending.value)?.label +
            "请求"
        : "";
  }
});
watch(
  () => hub.containerTarget,
  async (value) => {
    if (!value || value.engine !== props.asset.id) return;
    hub.containerTarget = undefined;
    if (!loaded.value) await run("list");
    if (!containers.value.some((c) => c.id === value.id)) {
      info.value = "未找到该容器，请刷新";
      return;
    }
    section.value = "containers";
    search.value = "";
    filter.value = "";
    select(value.id);
  },
  { immediate: true },
);
watch(
  () => hub.logTarget,
  async (target) => {
    if (!target || target.engine !== props.asset.id) return;
    hub.logTarget = undefined;
    if (busy.value) {
      info.value = "请等待当前操作完成后重试";
      return;
    }
    if (!loaded.value) await run("list");
    if (error.value || !props.visible || !loaded.value) return;
    const ids = target.ids
      .filter((id) => containers.value.some((c) => c.id === id))
      .slice(0, 32);
    if (!ids.length) {
      info.value = "异常容器已变化，请刷新列表";
      return;
    }
    streamIds.value = ids;
    section.value = "streams";
  },
  { immediate: true, flush: "post" },
);
</script>

<template>
  <a-modal
    v-model:open="prompt"
    title="连接 SSH 主机"
    ok-text="仅本次连接"
    @cancel="password = ''"
    @ok="
      prompt = false;
      run('list');
    "
    ><p>
      {{ mask(host?.name || "") }} ·
      {{ host?.ssh?.mode === "key" ? "私钥口令" : "登录密码" }}
    </p>
    <a-input-password v-model:value="password" autocomplete="off"
  /></a-modal>
  <div class="op-line op-head docker-head">
    <Boxes /><b>{{ mask(hub.describe(asset)) }}</b>
    <EngineExtras
      v-if="loaded"
      :key="asset.id"
      :asset="asset"
      :current="current"
      :containers="containers"
    />
    <small v-if="loaded">{{ containers.length }} 个容器</small>
    <div class="spacer" />
    <input
      v-if="section === 'containers'"
      class="op-text"
      type="search"
      v-model="search"
      aria-label="筛选容器"
      placeholder="筛选 Compose、容器或镜像"
    />
    <button
      v-if="section === 'containers' || section === 'watch'"
      class="play"
      @click="run('list')"
      :disabled="busy"
    >
      <RefreshCw :class="{ 'op-loader': pending === 'list' }" />{{
        pending === "list"
          ? loaded
            ? "刷新中"
            : "连接中"
          : loaded
            ? "刷新"
            : "加载容器"
      }}
    </button>
    <div v-if="busy" class="op-progress" aria-hidden="true"></div>
  </div>
  <nav v-if="loaded" class="op-line dk-nav">
    <button
      v-for="[key, label, icon] in pages"
      :key="key"
      :disabled="busy"
      :class="{ chosen: section === key }"
      @click="goto(key)"
    >
      <component :is="icon" />{{ label }}
    </button>
    <span class="spacer" /><button :disabled="busy" @click="goto('create')">
      <Plus />新建容器
    </button>
  </nav>
  <div v-if="error" class="ops-note failure op-line" role="alert">
    <span class="op-grow">{{ error }}</span>
    <button
      v-if="retry && (retry === 'list' || matchesSelection)"
      @click="run(retry)"
    >
      <RefreshCw />{{ retry === "list" && loaded ? "重新加载" : "重试" }}
    </button>
  </div>
  <DockerRelease
    v-if="current && releaseOpen"
    :key="current.id"
    :asset-id="asset.id"
    :target="destination()"
    :entry="rollbackEntry"
    :current="current"
    @close="
      releaseOpen = false;
      rollbackEntry = undefined;
    "
    @busy="working = $event"
    @updated="released"
  />
  <DockerConfig
    v-if="current && configOpen"
    :cloning="cloning"
    :key="current.id"
    :asset-id="asset.id"
    :target="destination()"
    :current="current"
    @close="configOpen = false"
    @busy="working = $event"
    @updated="
      (id, notice) => {
        configOpen = false;
        released(id, notice);
      }
    "
  />
  <DockerWatch
    v-if="section === 'watch'"
    :key="asset.id"
    :target="destination()"
    :visible="visible"
    :containers="containers"
    :asset-id="asset.id"
  />
  <DockerHistory
    v-else-if="section === 'releases'"
    :asset-id="asset.id"
    @rollback="fromHistory"
  />
  <DockerStreams
    v-else-if="section === 'streams'"
    :key="streamIds.join()"
    :asset-id="asset.id"
    :rows="containers"
    :scope="ruleScope"
    :initial="streamIds"
    :visible="visible"
  />
  <DockerRegistry
    v-else-if="section === 'registry'"
    :asset-id="asset.id"
    :target="destination()"
    @busy="working = $event"
  />
  <DockerDisk
    v-else-if="section === 'disk'"
    :asset-id="asset.id"
    :target="destination()"
    @busy="working = $event"
  />
  <DockerTools
    v-else-if="section !== 'containers'"
    :key="section"
    :page="section"
    :asset="asset"
    :rows="containers"
    :current="current"
    @busy="working = $event"
    @updated="updated"
  />
  <div v-else-if="!loaded && !busy" class="ops-empty">
    <Boxes />
    <h2>{{ mask(asset.name) }}</h2>
    <p>点击「加载容器」连接引擎并读取容器列表。详情、日志和用量按需获取。</p>
  </div>
  <div v-else-if="!loaded" class="docker-layout docker-loading">
    <div class="docker-list" aria-hidden="true">
      <i v-for="n in 7" :key="n" class="op-skeleton" />
    </div>
    <div class="container-detail">
      <div class="op-line" role="status">
        <Loader2 class="op-loader" />{{ progress }}
      </div>
      <i v-for="n in 4" :key="n" class="op-skeleton" aria-hidden="true" />
    </div>
  </div>
  <div v-else class="docker-layout" :aria-busy="busy">
    <div class="docker-list">
      <label class="op-line docker-filter"
        ><ListFilter />
        <select v-model="filter" aria-label="容器状态">
          <option value="">全部状态</option>
          <option v-for="state in states" :key="state" :value="state">
            {{ stateNames.get(state) || state }}
          </option>
        </select>
        <a-checkbox
          v-model:checked="batching"
          :disabled="busy"
          @change="
            clearPanel();
            checked = [];
            report = undefined;
          "
          >多选</a-checkbox
        >
      </label>
      <section v-for="[group, items] in groups" :key="group">
        <button
          class="compose-toggle"
          :aria-expanded="!collapsed.has(group)"
          @click="toggle(group)"
        >
          <component
            :is="collapsed.has(group) ? ChevronRight : ChevronDown"
            class="arrow"
          />
          <span>{{ mask(group) }}</span><small>{{ items.length }}</small>
        </button>
        <template v-if="!collapsed.has(group)">
          <div v-for="c in items" :key="c.id" class="op-line dk-row">
            <a-checkbox
              v-if="batching"
              :aria-label="'选择 ' + mask(c.name)"
              :disabled="busy"
              :checked="checked.includes(c.id)"
              @change="
                checked = checked.includes(c.id)
                  ? checked.filter((id) => id !== c.id)
                  : [...checked, c.id];
                report = undefined;
              "
            />
            <button
              :disabled="busy"
              :class="{ chosen: selected === c.id }"
              :title="mask(c.name)"
              @click="select(c.id)"
            >
              <i :class="{ running: c.state === 'running' }" /><span>{{
                mask(c.name)
              }}</span
              ><small>{{ stateNames.get(c.state) || c.state }}</small>
            </button>
          </div>
        </template>
      </section>
      <p v-if="!groups.length" class="ops-note">
        {{ containers.length ? "暂无匹配的容器" : "当前引擎没有容器" }}
      </p>
    </div>
    <div v-if="batching" class="container-detail">
      <h2>批量操作 · {{ checked.length }} 个容器</h2>
      <div class="op-line detail-actions">
        <button
          v-for="[a, l] in actions"
          :key="a"
          :disabled="busy || !checked.length || checked.length > 32"
          @click="batch(a, l)"
        >
          {{ l }}
        </button>
      </div>
      <small>每次最多 32 个，已勾选的容器在筛选后仍会保留。</small>
      <p v-for="c in selectedRows" :key="c.id">
        {{ mask(c.name) }} · {{ c.id.slice(0, 12) }}　{{
          report?.find((r) => r.id === c.id)?.ok
            ? "完成"
            : report?.find((r) => r.id === c.id)?.error
        }}
      </p>
    </div>
    <div v-else-if="current && matchesSelection" class="container-detail">
      <div class="op-line docker-title">
        <ContainerIcon />
        <h2>{{ mask(current.name) }}</h2>
        <button
          title="复制容器名"
          aria-label="复制容器名"
          @click="copyText(mask(current.name))"
        >
          <Copy />
        </button>
        <small :class="{ healthy: current.state === 'running' }">{{
          stateNames.get(current.state) || current.state
        }}</small>
      </div>
      <p>
        {{ mask(current.image) }} · {{ mask(current.compose || "独立容器") }}
      </p>
      <div class="op-line docker-controls">
        <code>{{ current.id.slice(0, 12) }}</code>
        <button
          title="复制完整容器 ID"
          aria-label="复制完整容器 ID"
          @click="copyText(current.id)"
        >
          <Copy />
        </button>
        <small>{{ mask(current.status) }}</small>
        <div class="op-line docker-lifecycle">
          <button
            v-if="!current.compose"
            class="op-stroke"
            :disabled="busy || current.state !== 'running'"
            @click="
              cloning = false;
              configOpen = true;
            "
          >
            编辑配置
          </button>
          <button
            v-if="!current.compose"
            class="op-stroke"
            :disabled="busy || current.state !== 'running'"
            @click="
              cloning = true;
              configOpen = true;
            "
          >
            克隆容器
          </button>
          <button
            v-for="cmd in controls"
            :key="cmd.action"
            class="op-stroke"
            @click="run(cmd.action)"
            :disabled="
              busy || !cmd.states.some((state) => state === current?.state)
            "
          >
            <Loader2
              v-if="pending === cmd.action"
              class="op-loader"
            /><component v-else :is="cmd.icon" />{{ cmd.label }}
          </button>
          <button
            class="op-stroke"
            :disabled="busy"
            :title="
              current.compose
                ? '更新或回滚所选 Compose 服务'
                : '独立容器更新与回滚'
            "
            @click="
              rollbackEntry = undefined;
              releaseOpen = true;
            "
          >
            <History />更新与回滚
          </button>
        </div>
      </div>
      <div class="op-line" style="flex-wrap: wrap">
        <ComposeScale
          v-if="current.compose"
          :key="current.id"
          :row="current"
          :asset="asset"
          :disabled="busy"
          @refresh="updated()"
        />
        <button
          :disabled="busy || current.state !== 'running'"
          @click="
            execDir = execUser = '';
            terminalForm = true;
          "
        >
          独立终端
        </button>
        <button :disabled="busy" @click="abnormal">异常日志</button>
        <button :disabled="busy" @click="latestRelease">最近发布与回滚</button>
        <button
          v-if="
            host?.kind === 'ssh' &&
            host.env === asset.env &&
            host.project === asset.project
          "
          @click="hub.openTerminal(host)"
        >
          主机终端
        </button>
      </div>
      <DockerDaily
        v-if="current"
        :key="current.id"
        :asset="asset.id"
        :row="current"
        :target="destination()"
        :busy="busy"
        @busy="working = $event"
        @updated="updated"
      />
      <div class="op-ok" v-if="info">{{ info }}</div>
      <div class="op-line detail-actions">
        <button
          v-for="view in views"
          :key="view.action"
          @click="run(view.action)"
          :aria-pressed="panel === view.action"
          :disabled="
            busy || (view.action === 'stats' && current.state !== 'running')
          "
        >
          <Loader2 v-if="pending === view.action" class="op-loader" /><component
            v-else
            :is="view.icon"
          />{{ view.label }}
        </button>
        <button
          :disabled="busy || current.state !== 'running'"
          @click="terminal('/bin/bash')"
        >
          <TerminalSquare />Bash
        </button>
        <button
          :disabled="busy || current.state !== 'running'"
          @click="terminal('/bin/sh')"
        >
          Sh
        </button>
        <button
          :disabled="busy || current.state !== 'running'"
          @click="goto('files')"
        >
          <FolderOpen />文件
        </button>
        <button
          :disabled="busy || !!current.compose"
          title="Compose 服务请从配置部署"
          @click="goto('rebuild')"
        >
          <Settings2 />重建
        </button>
      </div>
      <div v-if="busy" class="op-line docker-progress" role="status">
        {{ progress }}
      </div>
      <a-modal
        v-model:open="terminalForm"
        title="独立容器终端"
        ok-text="预览"
        cancel-text="取消"
        @ok="independent"
      >
        <p>{{ mask(current.name) }}</p>
        <p>
          Shell　<select v-model="execShell">
            <option
              v-for="s in ['/bin/sh', '/bin/bash', '/bin/ash', '/bin/zsh']"
              :key="s"
            >
              {{ s }}
            </option>
          </select>
        </p>
        <p>
          <input
            class="op-text"
            aria-label="容器用户"
            v-model="execUser"
            placeholder="用户或 UID，可选"
          />
        </p>
        <input
          class="op-text"
          aria-label="工作目录"
          v-model="execDir"
          placeholder="工作目录绝对路径，可选"
        />
      </a-modal>
      <div v-if="shell" class="dk-terminal">
        <TerminalPane
          :key="terminalKey"
          @reopen="terminal(shell)"
          :asset="host || asset"
          :docker="{
            id: asset.id,
            container: current.id,
            shell,
            name: current.name,
          }"
          :hosts="[]"
          :tab-key="tabKey"
          :visible="visible"
          auto-connect
          :number="1"
          active
          :font="14"
          :split="false"
        />
      </div>
      <DockerDetails
        v-else-if="panel === 'details' && details"
        :details="details"
        :asset="asset"
        :container="selected"
      />
      <DockerStats
        v-else-if="panel === 'stats' && history[selected]?.length"
        :history="history[selected]"
        :paused="paused"
        @pause="paused = !paused"
      />
      <DockerDiagnosis
        v-else-if="panel === 'diagnose' && diagnostic"
        :data="diagnostic"
        @logs="run('logs')"
        @stats="run('stats')"
        @refresh="run('diagnose')"
      />
      <DockerLogs
        v-else-if="panel === 'logs' && logs !== undefined"
        :scope="ruleScope"
        :errors-only="errorsOnly"
        :logs="logs"
        :paused="paused"
        @pause="paused = !paused"
        :busy="busy"
        @refresh="run('logs')"
      />
      <button
        v-else-if="!panel && !busy"
        class="docker-explore"
        :disabled="busy"
        @click="run('details')"
      >
        <Network /> 查看端口映射、挂载和网络 <ChevronRight />
      </button>
    </div>
    <div v-else class="ops-empty">
      <ContainerIcon />
      <p>
        {{
          groups.length
            ? "从左侧选择容器查看详情"
            : containers.length
              ? "请调整筛选条件"
              : "该引擎下暂无容器"
        }}
      </p>
    </div>
  </div>
</template>
<style scoped>
.dk-nav {
  border-bottom: 1px solid var(--line);
  padding: var(--gap) var(--pad);
  flex-wrap: wrap;
}
.dk-row button {
  min-width: 0;
  flex: 1;
}
.dk-terminal {
  display: flex;
  height: max(var(--op-input), 48vh);
}
.docker-filter {
  flex-wrap: wrap;
}
</style>
