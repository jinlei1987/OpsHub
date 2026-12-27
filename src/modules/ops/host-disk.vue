<script setup lang="ts">
import { computed, ref } from "vue";
import {
  Button as AButton,
  Input as AInput,
  Segmented as ASegmented,
} from "ant-design-vue";
import {
  ArrowLeft,
  ArrowUp,
  ChevronRight,
  Copy,
  HardDrive,
  Folder,
  File,
} from "lucide-vue-next";
import { api } from "../../api/client";
import { mask } from "../../api/privacy";
import { copyText } from "../../api/clipboard";
import { sizeLabel } from "../../stores/ssh-transfers";

type Entry = { path: string; used: number; size: number };
type Report = {
  used: number;
  available: number;
  capacity: number;
  visited: number;
  excluded: number;
  errors: number;
  limited: boolean;
  omitted: number;
  directories: Entry[];
  files: Entry[];
};
const props = defineProps<{
  session: string;
  target: string;
  initial: string;
}>();
defineEmits<{ back: [] }>();
const path = ref(props.initial),
  root = ref(""),
  data = ref<Report>(),
  busy = ref(false),
  error = ref(""),
  section = ref("目录排行");
const folders = computed(() => section.value === "目录排行");
const rows = computed(
  () => (folders.value ? data.value?.directories : data.value?.files) ?? [],
);
const parent = (value: string) => value.slice(0, value.lastIndexOf("/")) || "/";
const percent = (bytes: number) =>
  data.value?.used ? Math.min(100, (100 * bytes) / data.value.used) : 0;
async function scan(value: string) {
  if (busy.value) return;
  if (
    !value.startsWith("/") ||
    value.split("/").includes("..") ||
    mask(value) !== value
  ) {
    error.value = "请输入完整的绝对目录，不能包含上级跳转或敏感号码";
    return;
  }
  busy.value = true;
  error.value = "";
  path.value = value;
  try {
    const response = await api<Report>("ssh_host", {
      session: props.session,
      action: "diskUsage",
      unit: value,
    });
    if (!Array.isArray(response?.directories) || !Array.isArray(response.files))
      throw Error("主机未返回有效的排行");
    root.value = value;
    data.value = response;
    section.value = "目录排行";
  } catch (e) {
    error.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section class="disk-usage" aria-label="磁盘空间分析" :aria-busy="busy">
    <header class="op-line">
      <button @click="$emit('back')" title="返回主机监控"><ArrowLeft /></button>
      <strong>空间分析</strong>
      <span class="host" :title="mask(target)">{{ mask(target) }}</span>
      <button
        :disabled="busy || !root || root === '/'"
        title="分析上级目录"
        @click="scan(parent(root))"
      >
        <ArrowUp />
      </button>
      <a-input
        aria-label="分析目录"
        v-model:value="path"
        :disabled="busy"
        @press-enter="scan(path)"
      />
      <a-button type="primary" :loading="busy" @click="scan(path)">{{
        busy ? "分析中" : "开始分析"
      }}</a-button>
    </header>
    <p v-if="error" role="alert">{{ error }}</p>
    <div v-if="!data" class="empty">
      <HardDrive /><b>{{
        busy ? "正在统计分配的磁盘块…" : "找出占用空间最多的目录和文件"
      }}</b>
      <span
        >仅读取当前文件系统的元数据，跳过符号链接和其他挂载点。最多检查 10
        万项，约 12 秒。</span
      >
    </div>
    <template v-else>
      <div class="op-line summary">
        <a-segmented
          size="small"
          v-model:value="section"
          :options="['目录排行', '大文件排行']"
        />
        <span class="host" :title="mask(root)">{{ mask(root) }}</span>
        <span
          >已统计 <b>{{ sizeLabel(data.used) }}</b></span
        >
        <span
          >分区可用 {{ sizeLabel(data.available) }} /
          {{ sizeLabel(data.capacity) }}</span
        >
      </div>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th>{{ folders ? "一级子目录" : "文件路径" }}</th>
              <th>占统计量</th>
              <th>实际占用</th>
              <th v-if="!folders">文件大小</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in rows" :key="row.path">
              <td>
                <div class="op-line">
                  <component :is="folders ? Folder : File" />
                  <button
                    v-if="folders"
                    class="name"
                    :disabled="busy || mask(row.path) !== row.path"
                    @click="scan(row.path)"
                    :title="mask(row.path)"
                  >
                    {{ mask(row.path.split("/").at(-1) || row.path)
                    }}<ChevronRight />
                  </button>
                  <span v-else class="file" :title="mask(row.path)">{{
                    mask(row.path)
                  }}</span>
                </div>
              </td>
              <td>
                <div class="op-line">
                  <span class="bar"
                    ><i :style="{ width: percent(row.used) + '%' }" /></span
                  >{{ percent(row.used).toFixed(1) }}%
                </div>
              </td>
              <td>{{ sizeLabel(row.used) }}</td>
              <td v-if="!folders">{{ sizeLabel(row.size) }}</td>
              <td>
                <button title="复制路径" @click="copyText(mask(row.path))">
                  <Copy />
                </button>
                <button
                  v-if="!folders"
                  title="分析所在目录"
                  :disabled="
                    busy || mask(parent(row.path)) !== parent(row.path)
                  "
                  @click="scan(parent(row.path))"
                >
                  <Folder />
                </button>
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="!rows.length" class="empty">
          {{
            folders
              ? "没有可列出的子目录，可切换到大文件排行"
              : "没有可列出的普通文件"
          }}
        </div>
      </div>
      <footer role="status">
        <b v-if="data.limited || data.errors || data.omitted"
          >部分结果 · {{ data.limited ? "已达扫描上限 · " : "" }}未读
          {{ data.errors }} 项 · 省略 {{ data.omitted }} 项　</b
        >
        已检查 {{ data.visited }} 项 · 排除 {{ data.excluded }} 项 ·
        按实际占用列出前 30 项，硬链接仅计一次
      </footer>
    </template>
  </section>
</template>
<style scoped>
.disk-usage {
  display: flex;
  flex-direction: column;
  height: 100%;
  font-size: var(--small);
  font-variant-numeric: tabular-nums;
}
header,
.summary,
footer,
p {
  flex: none;
  padding: var(--gap) var(--pad);
  white-space: nowrap;
  overflow: auto;
  border-bottom: 1px solid var(--line);
}
header :deep(input) {
  flex: 1;
  min-width: var(--op-field);
  max-width: var(--model-grid);
  font-family: var(--mono);
}
.host,
.file,
.name {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  min-width: 0;
  flex: 1;
  text-align: left;
}
.host {
  color: var(--secondary);
}
.name,
.empty svg,
td svg {
  color: var(--accent);
}
.name {
  display: block;
}
.name svg {
  vertical-align: middle;
  margin-left: var(--sm);
}
.scroll {
  flex: 1;
  overflow: auto;
}
table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
  min-width: var(--manager-width);
}
td,
th {
  height: var(--row);
  text-align: right;
  padding: 0 var(--pad);
  border-bottom: 1px solid var(--grid);
}
th {
  background: var(--wash);
  position: sticky;
  top: 0;
  color: var(--secondary);
}
th:first-child {
  text-align: left;
}
th:not(:first-child) {
  width: var(--model-actions);
}
th:nth-child(2) {
  width: var(--op-field);
}
th:last-child {
  width: calc(var(--op-badge) * 3);
}
tr:hover {
  background: var(--hover);
}
.bar {
  flex: 1;
  height: var(--tree-gap);
  background: var(--line);
  border-radius: var(--radius);
  overflow: hidden;
}
i {
  display: block;
  background: var(--brand);
  height: 100%;
}
.empty {
  flex: 1;
  display: grid;
  align-content: center;
  justify-items: center;
  gap: var(--gap);
  padding: var(--lg);
  color: var(--secondary);
  text-align: center;
}
.empty svg {
  width: var(--op-size);
  height: var(--op-size);
}
.empty b,
strong {
  color: var(--ink);
  font-size: var(--font);
}
footer {
  color: var(--secondary);
  border-top: 1px solid var(--line);
}
footer b,
p {
  color: var(--amber);
}
</style>
