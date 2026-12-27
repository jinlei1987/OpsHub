<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  Dropdown as ADropdown,
  Menu as AMenu,
  MenuItem as AMenuItem,
  MenuDivider as AMenuDivider,
  Modal,
  message,
} from "ant-design-vue";
import {
  FolderInput,
  FolderOutput,
  Archive,
  LockKeyhole,
  LockKeyholeOpen,
  Settings2,
  KeyRound,
  KeySquare,
  Vault,
  Import,
  ShieldCheck,
} from "lucide-vue-next";
import { api } from "../../api/client";
import { mask } from "../../api/privacy";
import {
  access,
  unlocked,
  showRecovery,
  type ProjectStatus,
} from "../../api/project-access";
import { useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";

import ProjectPackage from "./project-package.vue";
import WorkspaceBackups from "./workspace-backups.vue";
const packageMode = ref<"export" | "import">();
const backups = ref(false);
const hub = useOps(),
  ws = useWorkspace();
const isOpen = computed(() => unlocked.has(hub.project));
const configured = ref<boolean>();
const hasRecovery = ref(false);
watch(
  () => hub.project,
  () => {
    hasRecovery.value = false;
    configured.value = undefined;
  },
);
async function status(project: string) {
  const state = await api<ProjectStatus>("project_status", {
    project,
  });
  if (hub.project === project) {
    configured.value = state.configured;
    hasRecovery.value = state.recovery;
  }
  return state.configured;
}
function unlock(importing = false) {
  access(hub.project, importing).catch((e) => message.warning(String(e)));
}
async function password() {
  const project = hub.project;
  try {
    const exists = await status(project);
    if (hub.project !== project) return;
    if (exists) hub.managing = "password";
    else await access(project);
  } catch (e) {
    message.warning(String(e));
  }
}
async function manageRecovery() {
  const project = hub.project;
  try {
    const exists = await status(project);
    if (hub.project !== project) return;
    if (!exists) return await access(project);
    if (
      (await showRecovery(
        project,
        isOpen.value
          ? { mode: "issue", replace: hasRecovery.value }
          : { mode: "reset", available: hasRecovery.value },
      )) &&
      hub.project === project
    )
      hasRecovery.value = true;
  } catch (e) {
    message.warning(String(e));
  }
}
function lockCurrent() {
  const project = hub.project;
  Modal.confirm({
    title: "锁定「" + mask(hub.title) + "」？",
    content:
      "将关闭该项目的数据库标签并清除临时凭据。已保存的连接和密码会保留，其他项目不受影响。",
    okText: "确认锁定",
    cancelText: "取消",
    async onOk() {
      try {
        await ws.lockProject(project);
        message.success("当前项目已锁定");
      } catch (e) {
        message.warning(e instanceof Error ? e.message : String(e));
      }
    },
  });
}
function lockAll() {
  Modal.confirm({
    title: "锁定全部项目？",
    content:
      "OpsHub 将重新启动，断开所有会话并清除已解锁的项目密钥。请先保存工作。",
    okText: "锁定并重启",
    cancelText: "取消",
    onOk: () => api("project_lock").catch((e) => message.warning(String(e))),
  });
}
function refresh(open: boolean) {
  if (open)
    void status(hub.project).catch(() => {
      configured.value = undefined;
    });
}
</script>

<template>
  <a-dropdown
    :trigger="['click']"
    placement="bottomRight"
    @open-change="refresh"
  >
    <button
      :title="isOpen ? '项目管理 · 已解锁' : '项目管理 · 已锁定'"
      :aria-label="isOpen ? '项目管理，已解锁' : '项目管理，已锁定'"
    >
      <LockKeyholeOpen v-if="isOpen" class="unlocked" />
      <LockKeyhole v-else />
    </button>
    <template #overlay>
      <a-menu>
        <a-menu-item key="unlock" :disabled="isOpen" @click="unlock()">
          <template #icon
            ><LockKeyholeOpen :class="{ unlocked: isOpen }"
          /></template>
          <span v-if="isOpen" class="unlocked">当前项目已解锁</span
          ><template v-else>解锁当前项目</template>
        </a-menu-item>
        <a-menu-divider />
        <a-menu-item key="manage" @click="hub.managing = 'resources'"
          ><template #icon><Settings2 /></template>项目管理</a-menu-item
        >
        <a-menu-item key="password" @click="password"
          ><template #icon><KeyRound /></template
          >{{
            !isOpen && configured === false ? "设置项目密码" : "修改项目密码"
          }}</a-menu-item
        >
        <a-menu-item
          v-if="isOpen || configured"
          key="recovery"
          @click="manageRecovery"
          ><template #icon><KeySquare /></template
          >{{
            isOpen
              ? hasRecovery
                ? "更换恢复密钥"
                : "生成恢复密钥"
              : "忘记项目密码"
          }}</a-menu-item
        >
        <a-menu-item key="credentials" @click="hub.managing = 'credentials'"
          ><template #icon><Vault /></template>管理已保存凭据</a-menu-item
        >
        <a-menu-item key="import" @click="unlock(true)"
          ><template #icon><Import /></template>导入旧系统凭据</a-menu-item
        >
        <a-menu-divider />
        <a-menu-item key="export" @click="packageMode = 'export'"
          ><template #icon><FolderOutput /></template>导出加密项目</a-menu-item
        >
        <a-menu-item key="import-project" @click="packageMode = 'import'"
          ><template #icon><FolderInput /></template>导入加密项目</a-menu-item
        >
        <a-menu-item key="backups" @click="backups = true"
          ><template #icon><Archive /></template>工作区备份与恢复</a-menu-item
        >
        <a-menu-divider />
        <a-menu-item key="current" :disabled="!isOpen" @click="lockCurrent"
          ><template #icon><LockKeyhole /></template>锁定当前项目</a-menu-item
        >
        <a-menu-item key="all" @click="lockAll"
          ><template #icon><ShieldCheck /></template>锁定全部项目</a-menu-item
        >
      </a-menu>
    </template>
  </a-dropdown>
  <ProjectPackage
    v-if="packageMode"
    :mode="packageMode"
    @close="packageMode = undefined"
  />
  <WorkspaceBackups v-if="backups" @close="backups = false" />
</template>
<style scoped>
.unlocked {
  color: var(--green);
}
</style>
