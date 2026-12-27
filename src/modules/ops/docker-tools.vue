<script setup lang="ts">
import { Channel } from "@tauri-apps/api/core";
import { api } from "../../api/client";
import { safeDraft } from "../../api/privacy";
import DockerNetworks from "./docker-networks.vue";
import ComposeProject from "./compose-project.vue";
import ComposeSources from "./compose-sources.vue";
import { watch, computed, onMounted, ref, reactive } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  Textarea as ATextarea,
  Select as ASelect,
  message,
} from "ant-design-vue";
import {
  Folder,
  File,
  ArrowUp,
  RefreshCw,
  Loader2,
  Download,
  Upload,
} from "lucide-vue-next";
import { mask } from "../../api/privacy";
import { useOps, type Asset } from "../../stores/ops";
import { preview, request, scrub, type Container } from "./docker-client";
const titles = {
  images: "镜像",
  projects: "Compose",
  networks: "网络",
  volumes: "存储卷",
  files: "容器文件",
  create: "新建容器",
  rebuild: "重建容器",
};
const props = defineProps<{
  page: keyof typeof titles;
  asset: Asset;
  rows: Container[];
  current?: Container;
}>();
const emit = defineEmits<{ busy: [value: boolean]; updated: [id?: string] }>();
const hub = useOps();
const list = ref<string[][]>([]),
  details = ref<string[][]>(),
  busy = ref(false),
  error = ref(""),
  name = ref(""),
  image = ref(""),
  path = ref("/"),
  editing = ref(""),
  text = ref(""),
  rev = ref(""),
  search = ref(""),
  report = ref("");
const cfg = reactive({
  name: props.page === "rebuild" ? props.current?.name || "" : "",
  image: props.page === "rebuild" ? props.current?.image || "" : "",
  ports: "",
  mounts: "",
  env: "",
  restart: "no",
});
const buildTag = ref(""),
  directory = ref(""),
  params = ref(""),
  buildLog = ref(""),
  archiveDest = ref("");
async function build() {
  if (busy.value || !safeDraft(params.value)) return;
  const options = {
    directory: directory.value,
    image: buildTag.value,
    text: params.value,
  };
  if (
    !(await preview(
      "构建镜像",
      [
        target.value,
        options.image,
        options.directory || "下一步选择本地目录",
        options.text,
        "只选择可信上下文，将执行 Dockerfile，可能覆盖同名标签。",
      ].join("\n"),
    ))
  )
    return;
  const progress = new Channel<number[]>(),
    decoder = new TextDecoder();
  buildLog.value = "";
  let log = "";
  progress.onmessage = (data) => {
    log = (log + decoder.decode(new Uint8Array(data), { stream: true })).slice(
      -48000,
    );
    buildLog.value = scrub(log.slice(0, log.lastIndexOf("\n") + 1));
  };
  busy.value = true;
  emit("busy", true);
  try {
    const res = await api<{ cancelled?: boolean }>("docker_request", {
      id: props.asset.id,
      container: "",
      action: "buildImage",
      options,
      progress,
    });
    if (!res.cancelled) {
      message.success("构建完成");
      buildLog.value = scrub(log);
    }
  } catch (e) {
    message.error(scrub(String(e)));
  } finally {
    busy.value = false;
    emit("busy", false);
    load();
  }
}
const templateKey = [
  "container-templates",
  props.asset.project,
  props.asset.env,
  props.asset.id,
].join(":");
type Preset = Omit<typeof cfg, "env">;
const templates = ref<Preset[]>([]);
try {
  templates.value = JSON.parse(localStorage.getItem(templateKey) || "[]");
} catch {
  message.warning("模板无法读取");
}
async function usePreset(item: Preset) {
  if (
    (cfg.name || cfg.image || cfg.env || cfg.ports || cfg.mounts) &&
    !(await preview("替换未提交的表单内容", item.name + " · 当前草稿将被清空"))
  )
    return;
  Object.assign(cfg, {
    name: item.name,
    image: item.image,
    ports: item.ports,
    mounts: item.mounts,
    restart: item.restart,
    env: "",
  });
}
function saveTemplate() {
  const { name, image, ports, mounts, restart } = cfg;
  const item = { name, image, ports, mounts, restart };
  if (!name || !image || !safeDraft(JSON.stringify(item)))
    return message.warning("请填写名称和镜像，模板不可包含敏感参数");
  if (templates.value.some((v) => v.name === name))
    return message.warning("模板名称已存在");
  const next = [...templates.value, item];
  localStorage.setItem(templateKey, JSON.stringify(next));
  templates.value = next;
}
const headings = {
  images: ["仓库", "标签", "大小", "创建时间", "镜像 ID"],
  projects: ["项目", "状态", "主机配置路径"],
  networks: ["网络", "驱动", "范围", "ID"],
  volumes: ["卷名", "驱动", "空间占用", "引用数"],
  files: ["文件"],
  create: [],
  rebuild: [],
};
const filtered = computed(() =>
  list.value.filter((row) =>
    row.join(" ").toLowerCase().includes(search.value.trim().toLowerCase()),
  ),
);
const members = computed(() =>
  props.rows.filter((c) => c.compose && c.compose === name.value),
);
const project = computed(() => props.page === "projects");
const files = computed(() => props.page === "files");
const creating = computed(
  () => props.page === "create" || props.page === "rebuild",
);
const associated = computed(
  () => props.page === "networks" || props.page === "volumes",
);
const target = computed(() =>
  [hub.caption(props.asset), props.asset.env, hub.describe(props.asset)].join(
    " · ",
  ),
);
const source = ref("");
type ServicePlan = {
  name: string;
  image?: string;
  deps: string[];
  ports: string[];
  mounts: number;
  allowed: boolean;
};
const plan = ref<ServicePlan[]>([]),
  version = ref(""),
  chosen = ref<string[]>([]);
function discardPlan() {
  plan.value = [];
  version.value = "";
  chosen.value = [];
}
watch([name, text, () => props.asset.id], discardPlan, { flush: "sync" });
function submitPlan() {
  const services = [...chosen.value];
  const detail = plan.value
    .filter((s) => services.includes(s.name))
    .map((s) => s.name + " · " + s.image)
    .join("\n");
  void run(
    "deploy",
    { name: name.value, text: text.value, revision: version.value, services },
    "部署 Compose",
    name.value +
      "\n" +
      detail +
      "\n仅部署勾选服务，可能替换容器并访问主机文件。不启动依赖，不清理其他服务和卷。",
  );
}
const overview = ref("");
function filename(row: string[]) {
  return (path.value === "/" ? "" : path.value) + "/" + row[1];
}
function tag(row: string[]) {
  return row[0] === "<none>" || row[1] === "<none>"
    ? row[4]
    : row[0] + ":" + row[1];
}
const layers = ref<string[][]>(),
  transferRow = ref<string[]>(),
  dest = ref("");
const destinations = computed(() =>
  hub.assets.filter(
    (a) =>
      a.kind === "docker" &&
      a.project === props.asset.project &&
      a.env === props.asset.env &&
      a.via !== props.asset.via,
  ),
);
async function imageTool(r: string[], send = false) {
  if (busy.value) return;
  const dst = destinations.value.find((a) => a.id === dest.value);
  if (send && !dst) return;
  busy.value = true;
  emit("busy", true);
  try {
    if (send && dst) {
      if (
        !(await preview(
          "传输镜像",
          target.value +
            " → " +
            hub.describe(dst) +
            " · " +
            dst.name +
            "\n" +
            tag(r) +
            " · " +
            r[4] +
            "\n经本机流式中转，最大 16 GiB。目标可能保留未打标签的镜像。",
        ))
      )
        return;
      const result = await request(props.asset.id, "relayImage", "", {
        image: tag(r),
        revision: r[4],
        service: dst.id,
      });
      if (!result.cancelled) {
        transferRow.value = undefined;
        message.success("传输完成，已核对镜像 ID");
      }
    } else
      layers.value =
        (await request(props.asset.id, "layers", "", { revision: r[4] }))
          .rows || [];
  } catch (e) {
    message.error(scrub(String(e)));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
function up() {
  return path.value.slice(0, path.value.lastIndexOf("/")) || "/";
}
async function run(
  action: string,
  options: Record<string, unknown> = {},
  label = "",
  subject = "",
) {
  if (busy.value) return;
  busy.value = true;
  emit("busy", true);
  error.value = report.value = "";
  const id = files.value || action === "rebuild" ? props.current?.id || "" : "";
  let refresh = false,
    update = false,
    selected: string | undefined;
  try {
    if (
      label &&
      !(await preview(
        label,
        target.value +
          "\n" +
          (id ? props.current?.name + " · " + id.slice(0, 12) + "\n" : "") +
          subject,
      ))
    )
      return;
    const r = await request<
      import("./docker-client").Reply & { services?: ServicePlan[] }
    >(props.asset.id, action, id, options);
    if (action === "deployPlan" && !r.cancelled) {
      if (!r.services?.length || !r.revision) throw Error("未能读取服务");
      if (options.name !== name.value || options.text !== text.value) return;
      plan.value = r.services;
      version.value = r.revision;
      chosen.value = [];
      return;
    }
    if (action === "deploy" && !r.cancelled) discardPlan();
    if (r.cancelled) return;
    if (action === props.page && !creating.value) {
      list.value = r.rows || [];
      if (files.value) {
        path.value = String(options.path);
        editing.value = "";
        text.value = "";
        search.value = "";
      }
      if (associated.value) {
        name.value = "";
        details.value = undefined;
      }
    } else if (action === "network" || action === "volume") {
      name.value = String(options.name);
      details.value = r.rows || [];
    } else if (
      action === "read" ||
      action === "composeOpen" ||
      action === "projectRead"
    ) {
      // 编辑器只绑定原文。脱敏仅用于日志、错误和确认弹窗，避免把替换符写回文件。
      source.value = action === "projectRead" ? String(options.name) : "";
      if (source.value) name.value = source.value;
      text.value = r.text ?? "";
      editing.value = r.file || String(options.path);
      rev.value = r.revision || "";
    } else if (r.results) {
      report.value = r.results
        .map(
          (v) =>
            (members.value.find((c) => c.id === v.id)?.name ||
              v.id.slice(0, 12)) +
            " · " +
            (v.ok ? "完成" : v.error),
        )
        .join("\n");
    } else {
      if (action === "composeSave") source.value = "";
      if (r.revision) rev.value = r.revision;
      if (r.file && !source.value) editing.value = r.file;
      message.success(
        label + "完成" + (r.backup ? " · 已保留 " + mask(r.backup) : ""),
        6,
      );
      if (creating.value) {
        selected = r.created;
        update = true;
      } else
        refresh = [
          "pull",
          "removeImage",
          "load",
          "upload",
          "deploy",
          "volumeImport",
          "volumeBackup",
          "volumeRestore",
        ].includes(action);
    }
  } catch (e) {
    error.value = scrub(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
  if (refresh) load();
  if (update) emit("updated", selected);
}
function load() {
  if (!creating.value)
    void run(props.page, files.value ? { path: path.value } : {});
}
function copyVolume(name: string) {
  const restore = name.startsWith("opshub-backup-");
  void run(
    restore ? "volumeRestore" : "volumeBackup",
    { name },
    restore ? "恢复到新卷" : "备份卷",
    name +
      "\n使用本引擎可信 busybox:1.36 镜像。只读复制到同引擎新卷，校验内容，不覆盖已有卷。需要足够空间，不能替代异机备份。",
  );
}
function changeGroup(action: string, label: string) {
  const ids = members.value.map((c) => c.id);
  void run(
    action,
    { name: name.value, ids },
    label,
    name.value +
      " · 将影响当前项目的以下容器\n" +
      members.value.map((r) => r.name + " · " + r.id.slice(0, 12)).join("\n"),
  );
}
function create() {
  void run(
    props.page,
    { ...cfg },
    titles[props.page],
    cfg.name +
      " · " +
      cfg.image +
      "\n端口发布至所有网卡 · " +
      (cfg.ports || "无") +
      "\n挂载 · " +
      (cfg.mounts || "无") +
      "\n重启策略 · " +
      cfg.restart +
      (props.page === "rebuild"
        ? "\n将停止并重命名旧容器，仅使用当前表单和镜像默认配置。"
        : ""),
  );
}
onMounted(load);
</script>
<template>
  <AModal
    :open="!!layers"
    title="镜像分层 · 从新到旧"
    :footer="null"
    @cancel="layers = undefined"
    ><div class="layers">
      <p v-for="(l, i) in layers" :key="i">
        <b>{{ i + 1 }} · {{ l[1] }}</b
        >　{{ l[2] }}　{{ l[0]?.replace("sha256:", "").slice(0, 12) }}
      </p>
    </div></AModal
  >
  <AModal
    :open="!!transferRow"
    title="传输到其他引擎"
    :confirm-loading="busy"
    :ok-button-props="{ disabled: !dest }"
    ok-text="预览传输"
    cancel-text="取消"
    @cancel="!busy && (transferRow = undefined)"
    @ok="transferRow && imageTool(transferRow, true)"
    ><p>{{ transferRow && tag(transferRow) }} · 同项目同环境</p>
    <ASelect
      class="engine-choice"
      v-model:value="dest"
      :options="
        destinations.map((a) => ({
          value: a.id,
          label: mask(a.name + ' · ' + hub.describe(a)),
        }))
      "
    />
    <p v-if="!destinations.length">请先添加另一台 Docker 引擎。</p></AModal
  >
  <ComposeProject
    v-if="overview"
    :asset-id="asset.id"
    :project="overview"
    @close="overview = ''"
    @open="
      overview = '';
      $emit('updated', $event);
    "
  />
  <section class="container-detail dk-tools">
    <header class="op-line">
      <h2>
        {{ titles[page]
        }}<template v-if="files"> · {{ mask(current?.name || "") }}</template>
      </h2>
      <template v-if="!creating"
        ><small>{{ list.length }} 项</small><span class="spacer" /><input
          class="op-text"
          type="search"
          v-model="search"
          aria-label="筛选资源"
          placeholder="筛选资源" /><button
          :disabled="busy"
          @click="load"
          aria-label="刷新资源"
        >
          <RefreshCw :class="{ 'op-loader': busy }" /></button
      ></template>
    </header>
    <div v-if="error" role="alert" class="ops-note failure">{{ error }}</div>
    <div v-if="busy" class="op-line" role="status">
      <Loader2 class="op-loader" />正在处理，请稍候…
    </div>
    <fieldset :disabled="busy">
      <DockerNetworks
        v-if="page === 'networks'"
        :key="asset.id"
        :asset-id="asset.id"
        :target="target"
        :rows="rows"
        :list="list"
        @reload="load"
      />
      <div v-if="creating" class="dk-config">
        <div v-if="page === 'create'" class="op-line">
          <button @click="saveTemplate">保存为模板</button
          ><small>不保存环境变量</small
          ><button
            v-for="item in templates"
            :key="item.name"
            @click="usePreset(item)"
          >
            {{ mask(item.name) }}
          </button>
        </div>
        <p class="ops-note">
          {{ mask(target) }} ·
          仅使用目标引擎已有镜像。端口发布至所有网卡，挂载可访问主机数据。
        </p>
        <p v-if="page === 'rebuild'" class="ops-note failure">
          仅采用本表单和镜像默认值，原环境、端口、卷、网络和启动参数不会自动复制。旧容器停止后改名保留。回退前须先停止新容器。
        </p>
        <label
          >容器名称<a-input
            v-model:value="cfg.name"
            :disabled="page === 'rebuild'"
            placeholder="web"
        /></label>
        <label
          >镜像<a-input v-model:value="cfg.image" placeholder="nginx:alpine"
        /></label>
        <label
          >端口映射 · 每行一条<a-textarea
            v-model:value="cfg.ports"
            :rows="3"
            placeholder="8080:80"
        /></label>
        <label
          >挂载 · 每行一条<a-textarea
            v-model:value="cfg.mounts"
            :rows="3"
            placeholder="data:/data 或 /srv/site:/site:ro"
        /></label>
        <label
          >环境变量 · 每行一个 KEY=VALUE<a-textarea
            v-model:value="cfg.env"
            spellcheck="false"
            autocapitalize="off"
            autocorrect="off"
            :rows="3"
            autocomplete="off"
            placeholder="MODE=demo"
        /></label>
        <label
          >重启策略<a-select
            v-model:value="cfg.restart"
            :disabled="busy"
            :options="
              ['no', 'always', 'unless-stopped', 'on-failure'].map((value) => ({
                value,
                label: value,
              }))
            "
        /></label>
        <div class="op-line">
          <button
            class="play"
            :disabled="busy || !cfg.image || !cfg.name"
            @click="create"
          >
            预览并{{ page === "create" ? "创建" : "重建" }}
          </button>
        </div>
      </div>
      <template v-else>
        <details v-if="page === 'images'">
          <summary>Dockerfile 构建</summary>
          <div class="op-line">
            <a-input v-model:value="buildTag" placeholder="镜像:标签" /><a-input
              v-if="asset.via"
              v-model:value="directory"
              placeholder="远端 Dockerfile 绝对目录"
            /><button
              :disabled="
                busy ||
                !buildTag ||
                (!!asset.via && !directory) ||
                !safeDraft(params)
              "
              @click="build"
            >
              {{ asset.via ? "构建" : "选择目录并构建" }}
            </button>
          </div>
          <a-textarea
            v-model:value="params"
            placeholder="非敏感构建参数，每行 NAME=value，禁止传密码"
          />
          <pre style="overflow: auto; max-height: 25vh">{{ buildLog }}</pre>
        </details>
        <div class="op-line" v-if="page === 'volumes'">
          <button
            :disabled="busy"
            @click="
              run(
                'volumeImport',
                {},
                '从本机 TAR 恢复到新卷',
                '仅导入可信普通 TAR，最多 8 GiB，需预装 busybox:1.36',
              )
            "
          >
            从 TAR 恢复
          </button>
          <select v-if="destinations.length" v-model="archiveDest">
            <option value="">选择接收卷的引擎</option>
            <option v-for="a in destinations" :value="a.id" :key="a.id">
              {{ mask(a.name) }}
            </option>
          </select>
        </div>
        <div v-if="page === 'images'" class="op-line">
          <input
            class="op-text"
            aria-label="镜像名称"
            v-model.trim="image"
            placeholder="仓库/镜像:标签"
          /><button
            class="play"
            :disabled="!image || busy"
            @click="
              run('pull', { image }, '拉取镜像', image + ' · 可能更新同名标签')
            "
          >
            <Download />拉取</button
          ><button
            @click="
              run(
                'load',
                {},
                '导入镜像',
                '从本机选择镜像归档，可能更新同名标签',
              )
            "
          >
            <Upload />导入
          </button>
        </div>
        <div v-if="files" class="op-line">
          <button
            :disabled="path === '/'"
            aria-label="上级目录"
            @click="run('files', { path: up() })"
          >
            <ArrowUp /></button
          ><code>{{ mask(path) }}</code
          ><span class="spacer" /><button
            @click="
              run('upload', { path }, '上传文件', path + ' · 不覆盖同名文件')
            "
          >
            <Upload />上传文件
          </button>
        </div>
        <div v-if="files && editing" class="editor">
          <strong>{{ mask(editing) }}</strong><a-textarea
            :rows="14"
            v-model:value="text"
            autocomplete="off"
            autocapitalize="off"
            autocorrect="off"
            spellcheck="false"
          />
          <div class="op-line">
            <button
              @click="
                editing = '';
                text = '';
              "
            >
              关闭编辑</button
            ><button
              class="play"
              :disabled="busy"
              @click="
                run(
                  'write',
                  { path: editing, text, revision: rev },
                  '备份并保存',
                  editing,
                )
              "
            >
              备份并保存
            </button>
          </div>
        </div>
        <div v-else class="dk-scroll">
          <table>
            <thead>
              <tr>
                <th v-for="h in headings[page]" :key="h">{{ h }}</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="r in filtered"
                :key="r.join(':')"
                :class="{ picked: name && name === r[0] }"
              >
                <template v-if="files"
                  ><td>
                    <button
                      :disabled="r[0] === 'link'"
                      @click="
                        run(r[0] === 'dir' ? 'files' : 'read', {
                          path: filename(r),
                        })
                      "
                    >
                      <component :is="r[0] === 'dir' ? Folder : File" />{{
                        mask(r[1])
                      }}
                    </button>
                  </td>
                  <td>
                    <button
                      v-if="r[0] === 'file'"
                      @click="
                        run(
                          'download',
                          { path: filename(r) },
                          '下载文件',
                          filename(r),
                        )
                      "
                    >
                      下载</button
                    ><small v-else-if="r[0] === 'link'">符号链接</small>
                  </td></template
                >
                <template v-else
                  ><td v-for="(cell, i) in r" :key="i">
                    <ComposeSources
                      v-if="project && i === 2 && cell.includes(',')"
                      :paths="cell"
                    />
                    <template v-else>{{
                      page === "images" && i === 4
                        ? cell.replace("sha256:", "").slice(0, 12)
                        : mask(cell)
                    }}</template>
                  </td>
                  <td>
                    <div class="op-line">
                      <template v-if="page === 'images'"
                        ><button @click="imageTool(r)">分层</button
                        ><button
                          @click="
                            transferRow = r;
                            dest = destinations[0]?.id || '';
                          "
                        >
                          跨机传输</button
                        ><button
                          @click="
                            run('save', { image: tag(r) }, '导出镜像', tag(r))
                          "
                        >
                          导出</button
                        ><button
                          class="danger"
                          @click="
                            run(
                              'removeImage',
                              { image: tag(r), revision: r[4] },
                              '删除镜像',
                              tag(r) +
                                ' · ' +
                                r[4].slice(0, 19) +
                                ' · 非强制，不清理父镜像',
                            )
                          "
                        >
                          删除
                        </button></template
                      >
                      <template v-else-if="project">
                        <button :disabled="busy" @click="overview = r[0]">
                          项目详情</button
                        ><button
                          @click="
                            name = r[0];
                            report = '';
                          "
                        >
                          选择</button
                        ><button
                          v-if="!r[2].includes(',')"
                          :disabled="!r[2] || r[2] === '-'"
                          @click="
                            run(
                              'projectRead',
                              { name: r[0], path: r[2] },
                              '读取项目配置',
                              r[0] + ' · ' + r[2] + ' · 请确认路径可信',
                            )
                          "
                        >
                          打开配置</button
                        ><small
                          v-else
                          title="在容器页选择服务，点击「更新与回滚」"
                          >多文件只读</small
                        ></template
                      >
                      <button
                        v-else
                        @click="
                          run(page === 'networks' ? 'network' : 'volume', {
                            name: r[0],
                          })
                        "
                      >
                        关联容器
                      </button>
                      <template v-if="page === 'volumes'"
                        ><button
                          :disabled="busy"
                          @click="
                            run(
                              'volumeExport',
                              { name: r[0] },
                              '导出离线卷',
                              r[0] + ' · 明文 TAR，最多 8 GiB',
                            )
                          "
                        >
                          下载
                        </button>
                        <button
                          v-if="archiveDest"
                          :disabled="busy"
                          @click="
                            run(
                              'volumeSend',
                              { name: r[0], service: archiveDest },
                              '传输到新卷',
                              r[0] +
                                ' → ' +
                                destinations.find((a) => a.id === archiveDest)
                                  ?.name,
                            )
                          "
                        >
                          传输
                        </button></template
                      >
                      <button
                        v-if="page === 'volumes'"
                        :disabled="busy"
                        @click="copyVolume(r[0])"
                      >
                        {{
                          r[0].startsWith("opshub-backup-")
                            ? "恢复到新卷"
                            : "备份卷"
                        }}
                      </button>
                    </div>
                  </td></template
                >
              </tr>
            </tbody>
          </table>
          <p v-if="!filtered.length && !busy" class="ops-note">暂无匹配项</p>
        </div>
        <template v-if="associated && details"
          ><h3>{{ mask(name) }} · 关联容器</h3>
          <table>
            <thead>
              <tr>
                <th>容器</th>
                <th>{{ page === "networks" ? "IPv4" : "挂载位置" }}</th>
                <th>{{ page === "networks" ? "IPv6" : "读写" }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="r in details" :key="r.join(':')">
                <td>{{ mask(r[0]) }}</td>
                <td>{{ mask(r[1]) }}</td>
                <td>
                  {{
                    page === "networks"
                      ? r[2]
                      : r[2] === "true"
                        ? "读写"
                        : "只读"
                  }}
                </td>
              </tr>
            </tbody>
          </table>
          <p v-if="!details.length">未关联容器</p></template
        >
        <div v-if="project" class="editor">
          <div class="op-line">
            <input
              class="op-text"
              v-model.trim="name"
              aria-label="Compose 项目名"
              placeholder="Compose 项目名"
            /><button
              :disabled="!members.length"
              @click="changeGroup('composeRestart', '重启项目')"
            >
              重启项目</button
            ><button
              :disabled="!members.length"
              @click="changeGroup('composeStop', '停止项目')"
            >
              停止项目
            </button>
          </div>
          <pre v-if="report">{{ scrub(report) }}</pre>
          <p class="ops-note">
            可打开项目配置、本机 YAML 或粘贴配置。部署时相对路径以目标主机的
            Docker CLI 工作目录为准，建议使用绝对路径。
          </p>
          <div class="op-line">
            <button @click="run('composeOpen')">打开本机配置</button
            ><small>{{ mask(editing) }}</small>
          </div>
          <a-textarea
            v-model:value="text"
            autocomplete="off"
            autocapitalize="off"
            autocorrect="off"
            :rows="12"
            spellcheck="false"
            placeholder="services:"
          />
          <div class="op-line">
            <button
              :disabled="!text"
              @click="
                run(
                  'composeSave',
                  { text, revision: rev },
                  '保存本机配置',
                  '覆盖原配置前将备份',
                )
              "
            >
              保存配置
            </button>
            <button
              v-if="source"
              :disabled="source !== name || !text"
              @click="
                run(
                  'projectWrite',
                  { name, path: editing, text, revision: rev },
                  '备份并写入项目配置',
                  name + ' · ' + editing,
                )
              "
            >
              写回项目
            </button>
            <button
              class="play"
              :disabled="!name || !text"
              @click="run('deployPlan', { name, text })"
            >
              解析服务
            </button>
          </div>
          <div v-if="plan.length" class="deploy-services">
            <p>
              仅勾选需要部署的服务，依赖需自行选择。含构建或特殊权限的服务不可选。
            </p>
            <label v-for="s in plan" :key="s.name" class="op-line">
              <input
                type="checkbox"
                :value="s.name"
                v-model="chosen"
                :disabled="
                  !s.allowed ||
                  (!chosen.includes(s.name) && chosen.length >= 32)
                "
              />
              <b>{{ scrub(s.name) }}</b> {{ scrub(s.image || "无可用镜像") }}
              <small
                >{{ s.ports.join(" · ") }} · 挂载 {{ s.mounts }} · 依赖
                {{ scrub(s.deps.join("、") || "无") }}</small
              >
            </label>
            <button class="play" @click="submitPlan" :disabled="!chosen.length">
              预览部署
            </button>
          </div>
        </div>
      </template>
    </fieldset>
  </section>
</template>
<style scoped>
.layers {
  max-height: 55vh;
  overflow: auto;
}
.engine-choice {
  width: 100%;
}

.deploy-services label {
  padding: var(--gap);
  border-bottom: 1px solid var(--line);
  flex-wrap: wrap;
}
.deploy-services small {
  color: var(--secondary);
  margin-left: auto;
}
.dk-tools {
  display: flex;
  flex-direction: column;
  gap: var(--lg);
}
fieldset,
.editor,
.dk-config,
.dk-config label {
  display: flex;
  flex-direction: column;
  min-width: 0;
  gap: var(--pad);
  border: none;
  padding: 0;
  margin: 0;
}
fieldset:disabled {
  pointer-events: none;
  opacity: 0.65;
}
.dk-config {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  max-width: var(--op-chat);
}
.dk-config p,
.dk-config .op-line {
  grid-column: 1/-1;
  margin: 0;
}
.dk-config label {
  gap: var(--gap);
}
.op-line {
  flex-wrap: wrap;
}
button.danger {
  color: var(--red);
}
.dk-scroll {
  overflow: auto;
  max-height: 50vh;
}
table {
  width: 100%;
  border-collapse: collapse;
  text-align: left;
  font-size: var(--font);
}
th,
td {
  padding: var(--gap) var(--pad);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
th {
  color: var(--secondary);
  background: var(--wash);
  position: sticky;
  top: 0;
}
td:last-child {
  white-space: nowrap;
  width: 1%;
}
td .op-line {
  flex-wrap: nowrap;
}
td button {
  color: var(--accent);
}
.picked {
  background: var(--tint);
}
textarea,
code {
  font-family: var(--mono);
  overflow-wrap: anywhere;
}
</style>
