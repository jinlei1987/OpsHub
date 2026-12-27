<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { RefreshCw } from "lucide-vue-next";
import {
  Modal as AModal,
  Checkbox as ACheckbox,
  Input as AInput,
} from "ant-design-vue";
import { request, scrub } from "./docker-client";

const props = defineProps<{ assetId: string; target: string }>();
const emit = defineEmits<{ busy: [value: boolean] }>();
const names: Record<string, string> = {
  Images: "镜像",
  Containers: "容器",
  "Local Volumes": "本地卷",
  "Build Cache": "构建缓存",
};
const summary = ref<string[][]>([]),
  images = ref<string[][]>([]),
  busy = ref(false),
  error = ref(""),
  query = ref(""),
  unused = ref(true);
const selected = ref<string[]>([]),
  review = ref(false);
const identity = (r: string[]) => JSON.stringify([r[0], r[1], r[5]]);
const candidates = computed(() =>
  images.value.filter(
    (r) => r[2] === "0" && selected.value.includes(identity(r)),
  ),
);
function toggle(row: string[], checked: boolean) {
  const key = identity(row);
  selected.value = checked
    ? [...selected.value, key]
    : selected.value.filter((v) => v !== key);
}
const visible = computed(() =>
  images.value.filter(
    (r) =>
      (!unused.value || r[2] === "0") &&
      r.join(" ").toLowerCase().includes(query.value.trim().toLowerCase()),
  ),
);
async function load() {
  if (busy.value) return;
  busy.value = true;
  emit("busy", true);
  summary.value = [];
  images.value = [];
  selected.value = [];
  review.value = false;
  error.value = "";
  try {
    const totals = await request(props.assetId, "diskSummary");
    if (!totals.rows?.length || totals.rows.some((r) => r.length !== 5))
      throw Error("当前引擎未返回空间统计");
    summary.value = totals.rows;
    const details = await request(props.assetId, "diskImages");
    if (!details.rows || details.rows.some((r) => r.length !== 6))
      throw Error("镜像明细格式不兼容");
    images.value = details.rows;
  } catch (e) {
    error.value = scrub(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
const cache = ref(false),
  report = ref<string[]>([]);
async function clean() {
  if (busy.value) return;
  const jobs = cache.value
    ? [{ label: "构建缓存", action: "pruneCache", args: {} }]
    : candidates.value.map((row) => {
        const image =
          row[0] === "<none>" || row[1] === "<none>"
            ? row[5]
            : row[0] + ":" + row[1];
        return {
          label: image,
          action: "cleanImage",
          args: { image, revision: row[5] },
        };
      });
  if (!jobs.length) return;
  review.value = false;
  busy.value = true;
  emit("busy", true);
  report.value = [];
  try {
    for (const job of jobs) {
      try {
        const response = await request(props.assetId, job.action, "", job.args);
        if (response.cancelled) {
          report.value.push("已取消，剩余项未执行");
          break;
        }
        report.value.push(scrub(job.label) + " · 清理请求完成");
      } catch (e) {
        report.value.push(scrub(job.label + " · " + String(e)));
      }
    }
  } finally {
    busy.value = false;
    emit("busy", false);
    await load();
  }
}
onMounted(load);
</script>
<template>
  <section class="docker-disk" aria-label="Docker 空间分析" :aria-busy="busy">
    <header class="op-line">
      <strong>磁盘占用</strong><span class="op-grow">{{ scrub(target) }}</span>
      <button :disabled="busy" @click="load">
        <RefreshCw :class="{ spin: busy }" />{{
          busy ? "正在统计" : "重新分析"
        }}
      </button>
    </header>
    <p v-for="(line, i) in report" :key="i">{{ line }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
    <div class="totals">
      <article v-for="row in summary" :key="row[0]">
        <span
          >{{ names[row[0]] || row[0] }} · 活跃 {{ row[2] }} /
          {{ row[1] }}</span
        >
        <strong>{{ row[3] }}</strong>
        <small>可回收 {{ row[4] }}</small>
      </article>
    </div>
    <p>
      可回收量为引擎估算值。未引用的卷可能保存数据库文件，不参与清理。删除旧镜像会影响版本回滚。
    </p>
    <div class="op-line">
      <button
        :disabled="busy || !candidates.length"
        @click="
          cache = false;
          review = true;
        "
      >
        预览清理 · {{ candidates.length }}
      </button>
      <button
        :disabled="busy || !summary.length"
        @click="
          cache = true;
          review = true;
        "
      >
        清理构建缓存</button
      ><b>镜像明细 · {{ visible.length }}</b
      ><span class="spacer" /><a-checkbox v-model:checked="unused"
        >仅未引用</a-checkbox
      ><a-input
        size="small"
        v-model:value="query"
        placeholder="筛选镜像、标签或 ID"
        allow-clear
      />
    </div>
    <table>
      <thead>
        <tr>
          <th>选择</th>
          <th>镜像</th>
          <th>镜像 ID</th>
          <th>容器引用</th>
          <th>独占空间</th>
          <th>共享空间</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="r in visible" :key="r[5] + r[0] + r[1]">
          <td>
            <a-checkbox
              :aria-label="'选择镜像 ' + scrub(r[0] + ':' + r[1])"
              :disabled="r[2] !== '0' || busy"
              :checked="selected.includes(identity(r))"
              @change="(e) => toggle(r, !!e.target.checked)"
            />
          </td>
          <td>{{ scrub(r[0] + ":" + r[1]) }}</td>
          <td :title="r[5]">{{ r[5].replace("sha256:", "").slice(0, 12) }}</td>
          <td>{{ r[2] }}</td>
          <td>{{ r[3] }}</td>
          <td>{{ r[4] }}</td>
        </tr>
      </tbody>
    </table>
    <p v-if="!busy && !error && !visible.length">没有符合条件的镜像</p>
    <a-modal
      :open="review"
      title="清理范围预览"
      ok-text="继续确认"
      cancel-text="取消"
      @ok="clean"
      @cancel="review = false"
    >
      <b>{{ scrub(target) }}</b>
      <p v-if="cache">
        仅清理超过 7
        天的悬空构建缓存，不删除卷。清理不可撤销，后续构建可能变慢。
      </p>
      <template v-else
        ><p v-for="row in candidates" :key="identity(row)">
          {{ scrub(row[0] + ":" + row[1]) }} · {{ row[5].slice(0, 19) }} · 独占
          {{ row[3] }}
        </p>
        <p>
          逐项核对 ID
          和容器引用，确认后移除对应标签，不强制删除。共享层和同一镜像的多个标签不能重复计算。
        </p>
      </template></a-modal
    >
  </section>
</template>
<style scoped>
.docker-disk {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: var(--lg);
  font-variant-numeric: tabular-nums;
}
.totals {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(var(--op-field), 1fr));
  gap: var(--gap);
  margin-top: var(--pad);
}
article {
  display: grid;
  gap: var(--gap);
  background: var(--wash);
  padding: var(--pad);
  border-radius: var(--op-round);
}
article strong {
  font-size: var(--xl);
}
article small {
  color: var(--green);
}
p,
article span,
header span {
  color: var(--secondary);
  font-size: var(--small);
}
p {
  margin: var(--pad) 0;
}
p[role="alert"] {
  color: var(--red);
}
:deep(.ant-input-affix-wrapper) {
  max-width: var(--op-input);
}
table {
  width: 100%;
  margin-top: var(--pad);
  border-collapse: collapse;
}
th,
td {
  padding: var(--gap);
  text-align: right;
  border-bottom: 1px solid var(--line);
  white-space: nowrap;
}
th {
  position: sticky;
  top: 0;
  background: var(--wash);
  color: var(--secondary);
}
th:nth-child(2),
td:nth-child(2) {
  text-align: left;
  white-space: normal;
  overflow-wrap: anywhere;
}
</style>
