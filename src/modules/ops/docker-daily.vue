<script setup lang="ts">
import { computed, ref } from "vue";
import { Modal as AModal, Input as AInput, message } from "ant-design-vue";
import { copyText } from "../../api/clipboard";
import { preview, request, scrub, type Container } from "./docker-client";
const props = defineProps<{
  asset: string;
  target: string;
  row: Container;
  busy: boolean;
}>();
const emit = defineEmits<{ busy: [boolean]; updated: [string] }>();
const processes = ref<string[][]>(),
  name = ref(""),
  renaming = ref(false),
  search = ref(""),
  sort = ref(3);
const filtered = computed(() =>
  (processes.value ?? [])
    .filter((r) =>
      r.join(" ").toLowerCase().includes(search.value.toLowerCase()),
    )
    .sort((a, b) => +b[sort.value] - +a[sort.value]),
);
const detail = ref<{ title: string; headers: string[]; rows: string[][] }>();
async function run(action: string) {
  if (props.busy) return;
  const row = props.row;
  emit("busy", true);
  try {
    const options = {
      name: row.name,
      revision: row.state,
      service: name.value.trim(),
    };
    if (action === "fileChanges" || action === "healthHistory") {
      const r = await request(props.asset, action, row.id);
      const health = action === "healthHistory";
      detail.value = {
        title: health ? "健康检查记录" : "容器可写层变化",
        headers: health
          ? ["开始时间", "结束时间", "耗时", "退出码", "输出摘要"]
          : ["变化", "路径"],
        rows: (r.rows || []).map((values) =>
          health
            ? [
                values[0],
                values[1],
                Date.parse(values[1]) - Date.parse(values[0]) + " ms",
                values[2],
                values[3],
              ]
            : values.map(scrub),
        ),
      };
    } else if (action === "processes") {
      const r = await request(props.asset, action, row.id);
      processes.value = r.rows;
    } else if (action === "launchTemplate") {
      const r = await request<{ text: string; omitted: string[] }>(
        props.asset,
        action,
        row.id,
      );
      const command = scrub(r.text);
      if (
        await preview(
          "复制启动命令模板",
          command +
            "\n\n按当前配置重建常用参数，不会执行。请自行核对网络、端口、名称和其他选项。" +
            (r.omitted.length ? "已省略 " + r.omitted.join("、") : ""),
        )
      )
        await copyText(command);
    } else {
      const title =
        action === "pause"
          ? "暂停容器"
          : action === "unpause"
            ? "恢复容器"
            : "重命名容器";
      const impact =
        action === "rename"
          ? "新名称 " + options.service + "，依赖旧名称的访问可能失败。"
          : action === "pause"
            ? "容器进程将被冻结，服务会中断。"
            : "将继续运行容器内的全部进程。";
      if (
        !(await preview(
          title,
          [props.target, row.name, row.id, impact].join("\n"),
        ))
      )
        return;
      const r = await request(props.asset, action, row.id, options);
      if (!r.cancelled) {
        renaming.value = false;
        message.success(title + "成功");
        emit("updated", row.id);
      }
    }
  } catch (e) {
    message.error(scrub(String(e)));
  } finally {
    emit("busy", false);
  }
}
</script>
<template>
  <div class="op-line daily-actions">
    <button :disabled="busy" @click="run('fileChanges')">文件变更</button
    ><button :disabled="busy" @click="run('healthHistory')">
      健康检查记录
    </button>
    <button
      :disabled="busy || row.state !== 'running'"
      @click="run('processes')"
    >
      容器进程
    </button>
    <button :disabled="busy" @click="run('launchTemplate')">
      复制启动命令
    </button>
    <button
      :disabled="busy"
      v-if="!row.compose"
      @click="
        name = row.name;
        renaming = true;
      "
    >
      重命名
    </button>
    <button
      :disabled="busy"
      v-if="row.state === 'running'"
      @click="run('pause')"
    >
      暂停容器
    </button>
    <button
      :disabled="busy"
      v-if="row.state === 'paused'"
      @click="run('unpause')"
    >
      恢复容器
    </button>
  </div>
  <AModal
    :open="!!detail"
    :title="detail?.title + ' · ' + scrub(row.name)"
    width="80vw"
    :footer="null"
    @cancel="detail = undefined"
    ><div class="detail-report">
      <table>
        <thead>
          <tr>
            <th v-for="h in detail?.headers" :key="h">{{ h }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(record, i) in detail?.rows" :key="i">
            <td v-for="(v, j) in record" :key="j">{{ v }}</td>
          </tr>
        </tbody>
      </table>
      <p v-if="!detail?.rows.length">引擎未返回记录</p>
    </div></AModal
  >
  <a-modal
    v-model:open="renaming"
    title="重命名独立容器"
    ok-text="预览变更"
    :confirm-loading="busy"
    :ok-button-props="{ disabled: name.trim() === row.name || !name.trim() }"
    @ok="run('rename')"
    ><a-input v-model:value="name" aria-label="新容器名称"
  /></a-modal>
  <a-modal
    :open="!!processes"
    :title="'容器进程 · ' + scrub(row.name)"
    :width="820"
    :footer="null"
    @cancel="processes = undefined"
  >
    <div class="op-line">
      <a-input
        v-model:value="search"
        placeholder="搜索 PID、用户或进程名"
      /><button :disabled="busy" @click="run('processes')">刷新进程</button>
    </div>
    <p>
      引擎主机 PID · CPU 为进程生命周期平均占用，内存百分比按主机计算。最多 2000
      行。
    </p>
    <div class="process-table">
      <table>
        <thead>
          <tr>
            <th>进程名</th>
            <th>用户</th>
            <th>PID</th>
            <th>PPID</th>
            <th
              v-for="(label, i) in ['CPU %', '内存 %', 'RSS KiB']"
              :key="label"
            >
              <button @click="sort = i + 3">
                {{ label }}{{ sort === i + 3 ? " ↓" : "" }}
              </button>
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in filtered" :key="r[0]">
            <td v-for="i in [6, 2, 0, 1, 3, 4, 5]" :key="i">
              {{ scrub(r[i]) }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </a-modal>
</template>
<style scoped>
.detail-report {
  max-height: 62vh;
  overflow: auto;
}
.detail-report td,
.detail-report th {
  padding: var(--pad);
  text-align: left;
  overflow-wrap: anywhere;
}

.daily-actions {
  flex-wrap: wrap;
}
.process-table {
  max-height: 50vh;
  overflow: auto;
}
table {
  width: 100%;
  font-variant-numeric: tabular-nums;
}
th,
td {
  text-align: right;
  border-bottom: 1px solid var(--line);
  padding: 0.5em;
}
th {
  position: sticky;
  top: 0;
  background: var(--panel);
}
th:first-child,
td:first-child {
  text-align: left;
}
</style>
