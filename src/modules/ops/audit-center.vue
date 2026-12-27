<script setup lang="ts">
import { ref, watch } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  Select as ASelect,
} from "ant-design-vue";
import { ScrollText } from "lucide-vue-next";
import { useOps } from "../../stores/ops";
import { useProjectResources } from "../../stores/project-resources";
import { unlocked } from "../../api/project-access";
import { api } from "../../api/client";
import { mask } from "../../api/privacy";
const hub = useOps(),
  { resources } = useProjectResources();
type EventRow = {
  time: number;
  action: string;
  target: string;
  success: boolean;
};
const labels: Record<string, string> = {
  resource_health: "检测连接",
  connection_create: "新建连接",
  connection_update: "修改连接",
  connection_disconnect: "断开连接",
  connection_remove: "移除连接",
  database_query: "查询",
  table_edit: "编辑表",
  transfer: "传输数据",
  database_backup: "数据库备份",
  database_restore: "数据库恢复",
  database_scheduled_backup: "定时备份",
  backup_schedule_save: "设置备份计划",
  backup_schedule_stop: "停用备份计划",
  ssh_connect: "连接服务器",
  ssh_command: "执行命令",
  ssh_end: "断开终端",
  ssh_terminate: "结束进程",
  docker_deploy: "部署服务",
  docker_deployPlan: "解析服务",
  docker_start: "启动容器",
  docker_stop: "停止容器",
  docker_restart: "重启容器",
  project_save: "保存项目",
  project_link: "移动资源",
  project_lock_current: "锁定项目",
  project_access: "解锁项目",
  project_import: "导入旧系统凭据",
  project_forget: "取消记住凭据",
  workspace_restore: "恢复工作区",
  workspace_manual_backup: "手动备份工作区",
  workspace_auto_backup: "自动备份工作区",
};
const open = ref(false),
  busy = ref(false),
  page = ref(0),
  more = ref(false),
  outcome = ref("all"),
  scope = ref("project"),
  term = ref(""),
  rows = ref<EventRow[]>([]),
  error = ref("");
let revision = 0;
function target(id: string) {
  if (id === hub.project || /^0{8}-0{4}-0{4}-0{4}-0{12}$/.test(id))
    return scope.value === "project" ? mask(hub.title) : "本机";
  const item = resources.value.find((r) => r.id === id);
  return item ? mask(item.name) + " · " + item.environment : id.slice(0, 8);
}
async function load(index = 0) {
  const stamp = ++revision;
  busy.value = true;
  error.value = "";
  rows.value = [];
  more.value = false;
  try {
    const result = await api<{ rows: EventRow[]; more: boolean }>(
      "audit_history",
      {
        project: hub.project,
        system: scope.value === "system",
        page: index,
        term: term.value.trim(),
        success: outcome.value === "all" ? null : outcome.value === "ok",
      },
    );
    if (stamp !== revision) return;
    rows.value = result.rows;
    more.value = result.more;
    page.value = index;
  } catch {
    if (stamp === revision) error.value = "无法读取审计记录，请确认项目已解锁";
  } finally {
    if (stamp === revision) busy.value = false;
  }
}
watch([scope, outcome], () => {
  if (open.value) void load();
});
watch(
  () => unlocked.has(hub.project),
  (ok) => {
    if (!ok) open.value = false;
  },
);
watch(open, (show) => {
  if (show) void load();
  else {
    revision++;
    rows.value = [];
    busy.value = false;
  }
});
</script>
<template>
  <button class="op-stroke" @click="open = true"><ScrollText />操作审计</button>
  <a-modal
    v-model:open="open"
    title="操作审计"
    :footer="null"
    width="75%"
    destroy-on-close
  >
    <div class="op-line audit-tools">
      <a-select
        v-model:value="scope"
        aria-label="审计范围"
        :options="[
          { value: 'project', label: mask(hub.title) },
          { value: 'system', label: '本机工作区与驱动' },
        ]"
      />
      <a-select
        v-model:value="outcome"
        aria-label="审计结果"
        :options="[
          { value: 'all', label: '全部结果' },
          { value: 'ok', label: '成功' },
          { value: 'error', label: '失败' },
        ]"
      />
      <a-input
        v-model:value="term"
        allow-clear
        :maxlength="128"
        placeholder="操作代码或目标 ID"
        @pressEnter="load()"
      />
      <button :disabled="busy" class="primary" @click="load()">查询</button>
    </div>
    <div class="audit-table">
      <table>
        <thead>
          <tr>
            <th>本机时间</th>
            <th>操作</th>
            <th>目标</th>
            <th>结果</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, i) in rows" :key="i">
            <td>{{ new Date(row.time * 1000).toLocaleString() }}</td>
            <td>
              {{ labels[row.action] || row.action }}
              <small v-if="labels[row.action]">{{ row.action }}</small>
            </td>
            <td :title="row.target">{{ target(row.target) }}</td>
            <td :style="{ color: row.success ? 'var(--green)' : 'var(--red)' }">
              {{ row.success ? "成功" : "失败" }}
            </td>
          </tr>
        </tbody>
      </table>
      <p v-if="!rows.length" role="status">
        {{ busy ? "正在读取…" : error || "没有匹配的操作记录" }}
      </p>
    </div>
    <div class="op-line">
      <small class="op-grow"
        >仅记录本机操作摘要，不含 SQL、命令正文或凭据。</small
      ><button :disabled="busy || page === 0" @click="load(page - 1)">
        上一页</button
      >{{ page + 1
      }}<button :disabled="busy || !more" @click="load(page + 1)">
        下一页
      </button>
    </div>
  </a-modal>
</template>
<style scoped>
.audit-tools :deep(.ant-select) {
  min-width: var(--op-field);
}
.audit-table {
  max-height: 55vh;
  overflow: auto;
  margin-block: var(--pad);
}
table {
  border-collapse: collapse;
  width: 100%;
  text-align: left;
  font-size: var(--font);
}
th {
  position: sticky;
  top: 0;
  background: var(--wash);
}
td,
th {
  padding: var(--gap);
  border-bottom: 1px solid var(--line);
  overflow-wrap: anywhere;
}
small {
  color: var(--secondary);
}
</style>
