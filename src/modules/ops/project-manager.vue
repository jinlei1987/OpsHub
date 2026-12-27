<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import {
  Button as AButton,
  Input as AInput,
  Modal as AModal,
  message,
} from "ant-design-vue";
import {
  ArchiveRestore,
  Database,
  FolderKanban,
  KeyRound,
  Pencil,
  Trash2,
} from "lucide-vue-next";
import { api } from "../../api/client";
import {
  access,
  checkPassword,
  showRecovery,
  unlocked,
} from "../../api/project-access";
import { mask } from "../../api/privacy";
import { icons, useOps } from "../../stores/ops";
import { useWorkspace } from "../../stores/workspace";
import { useProjectResources } from "../../stores/project-resources";

const hub = useOps(),
  ws = useWorkspace(),
  { resources } = useProjectResources();
const project = hub.project;
const credentialsOnly = hub.managing === "credentials";
const directPassword = hub.managing === "password";
const listed = computed(() =>
  credentialsOnly
    ? resources.value.filter((r) => r.remembered)
    : resources.value,
);
watch(() => hub.project, close);
const archived = ref<{ id: string; name: string }[]>([]),
  saved = ref<string[]>([]);
const pending = ref(false),
  ready = ref(false),
  configured = ref(false),
  hasRecovery = ref(false),
  error = ref("");
const view = ref<"resources" | "deleted" | "password">("resources");
const old = ref(""),
  next = ref(""),
  again = ref("");
const hasModels = computed(
  () => !!project && hub.models.some((m) => m.project === project),
);
const empty = computed(() => !resources.value.length && !hasModels.value);
function close() {
  reset();
  hub.managing = "";
}
function rename() {
  close();
  hub.dialog = "rename";
}
function reset() {
  old.value = next.value = again.value = error.value = "";
  view.value = "resources";
}
async function run(work: () => Promise<void>) {
  if (pending.value || hub.project !== project) return;
  pending.value = true;
  error.value = "";
  try {
    await work();
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = false;
  }
}
async function load() {
  ready.value = false;
  const info = await api<{ archived: typeof archived.value; saved: string[] }>(
    "project_management",
    { project },
  );
  const state = await api<{ configured: boolean; recovery: boolean }>(
    "project_status",
    {
      project,
    },
  );
  configured.value = state.configured;
  hasRecovery.value = state.recovery;
  archived.value = info.archived;
  saved.value = info.saved;
  if (directPassword) view.value = "password";
  ready.value = true;
}
onMounted(() => run(load));
function setPassword() {
  if (configured.value) view.value = "password";
  else
    void run(async () => {
      await access(project);
      await load();
    });
}
async function forgot() {
  old.value = next.value = again.value = error.value = "";
  if (
    await showRecovery(project, { mode: "reset", available: hasRecovery.value })
  )
    close();
}
function changePassword() {
  error.value = checkPassword(next.value, again.value);
  if (error.value || !old.value) return;
  void run(async () => {
    await api("project_change_password", {
      project,
      old: old.value,
      new: next.value,
    });
    unlocked.add(project);
    if (directPassword) close();
    else reset();
    message.success("项目密码已修改");
  });
}
function confirmAction(
  title: string,
  content: string,
  okText: string,
  work: () => Promise<void>,
) {
  AModal.confirm({
    title,
    content,
    okText,
    okType: "danger",
    cancelText: "取消",
    onOk: () => run(work),
  });
}
function forget(id: string, name: string) {
  confirmAction(
    "取消记住「" + mask(name) + "」的凭据？",
    "仅清除 OpsHub 保存的凭据。当前会话继续使用，断开后需重新认证。旧系统凭据不受影响。",
    "确认取消记住",
    async () => {
      await api("project_forget", { project, id });
      await ws.inventory();
      await load();
      message.success("已取消记住");
    },
  );
}
function archive() {
  if (!project || !empty.value) return;
  confirmAction(
    "删除项目「" + mask(hub.title) + "」？",
    "项目将从侧栏隐藏，名称与加密数据会保留，可在「已删除项目」中恢复。",
    "确认删除",
    async () => {
      await api("project_archive", { project, restore: false });
      unlocked.delete(project);
      await ws.inventory();
      close();
      hub.overview("");
      message.success("项目已移至「已删除项目」");
    },
  );
}
function restore(id: string) {
  void run(async () => {
    await api("project_archive", { project: id, restore: true });
    unlocked.delete(id);
    await ws.inventory();
    close();
    hub.overview(id);
    message.success("项目已恢复");
  });
}
</script>
<template>
  <a-modal
    open
    centered
    :title="
      credentialsOnly
        ? '管理已保存凭据'
        : directPassword
          ? '修改项目密码'
          : '项目管理'
    "
    width="var(--manager-width)"
    :footer="null"
    :mask-closable="false"
    :closable="!pending"
    :keyboard="!pending"
    @cancel="close"
  >
    <section class="manager" :aria-busy="pending" :inert="pending || undefined">
      <div class="op-line summary">
        <FolderKanban /><strong class="op-grow">{{ mask(hub.title) }}</strong>
        <a-button
          v-if="project && hub.managing === 'resources' && view !== 'password'"
          type="text"
          @click="rename"
          ><Pencil />重命名</a-button
        >
        <a-button
          v-if="!credentialsOnly && view !== 'password' && ready"
          @click="setPassword"
          ><KeyRound />{{
            configured ? "修改项目密码" : "设置项目密码"
          }}</a-button
        >
      </div>
      <template v-if="view === 'password'">
        <div class="ops-form">
          <div class="wide password-field">
            <span class="op-line"
              ><label for="old-project-password">原项目密码</label
              ><span class="op-grow"></span
              ><a-button
                type="link"
                size="small"
                :disabled="pending"
                @click="forgot"
                >忘记密码？</a-button
              ></span
            ><a-input
              id="old-project-password"
              v-model:value="old"
              type="password"
              autocomplete="current-password"
              aria-label="原项目密码"
              autofocus
            />
          </div>
          <label
            >新项目密码<a-input
              v-model:value="next"
              type="password"
              autocomplete="new-password"
              aria-label="新项目密码"
          /></label>
          <label
            >确认新密码<a-input
              v-model:value="again"
              type="password"
              autocomplete="new-password"
              aria-label="确认新密码"
              @pressEnter="changePassword"
          /></label>
          <div class="ops-note">
            至少 8
            个字符。修改后，原有凭据、草稿、备份和已生成的恢复密钥仍可使用。
          </div>
        </div>
        <div class="op-line">
          <span class="op-grow"></span
          ><a-button @click="directPassword ? close() : reset()">取消</a-button
          ><a-button
            type="primary"
            :loading="pending"
            :disabled="!old || !next || !again"
            @click="changePassword"
            >确认修改</a-button
          >
        </div>
      </template>
      <template v-else-if="ready">
        <div v-if="!credentialsOnly" class="op-line sections">
          <button
            :aria-pressed="view === 'resources'"
            @click="
              view = 'resources';
              error = '';
            "
          >
            资源与凭据 · {{ resources.length }}
          </button>
          <button
            :aria-pressed="view === 'deleted'"
            @click="
              view = 'deleted';
              error = '';
            "
          >
            已删除项目 · {{ archived.length }}
          </button>
        </div>
        <template v-if="view === 'resources'">
          <div class="list">
            <div class="op-line item" v-for="r in listed" :key="r.id">
              <component
                :is="r.kind === 'database' ? Database : icons[r.kind]"
              />
              <div class="op-grow">
                <b>{{ mask(r.name) }}</b><small
                  >{{ r.type }} · {{ r.environment }}</small
                >
              </div>
              <span
                class="status-text"
                :class="{ saved: saved.includes(r.id) }"
                >{{
                  r.kind === "docker"
                    ? r.host
                      ? "共用 SSH 凭据"
                      : "本机引擎"
                    : saved.includes(r.id)
                      ? "已保存"
                      : r.remembered
                        ? "待导入或重新认证"
                        : "未记住"
                }}</span
              >
              <a-button
                v-if="r.remembered"
                type="link"
                size="small"
                @click="forget(r.id, r.name)"
                >取消记住</a-button
              >
              <a-button
                v-if="!credentialsOnly"
                type="link"
                size="small"
                @click="hub.move(r.id)"
                >移至项目</a-button
              >
            </div>
            <p v-if="!listed.length">
              {{
                credentialsOnly
                  ? "当前项目没有已记住的凭据"
                  : "暂无数据库、服务器或 Docker 资源"
              }}
            </p>
          </div>
          <small v-if="credentialsOnly"
            >这里只显示保存状态。通过 SSH 连接的 Docker 共用主机凭据。</small
          >
          <div v-else-if="project" class="op-line bottom">
            <small class="op-grow">{{
              hasModels
                ? "该项目还关联了 AI 中心的模型服务。"
                : empty
                  ? "删除后可在「已删除项目」中恢复。"
                  : "仅可删除空项目，请先移走资源。"
            }}</small>
            <a-button danger type="text" :disabled="!empty" @click="archive"
              ><Trash2 />删除项目</a-button
            >
          </div>
          <small v-else>演示项目为内置项目，名称固定，始终保留。</small>
        </template>
        <div v-else class="list">
          <div v-for="p in archived" :key="p.id" class="op-line item">
            <FolderKanban /><b class="op-grow">{{ mask(p.name) }}</b
            ><a-button type="link" @click="restore(p.id)"
              ><ArchiveRestore />恢复项目</a-button
            >
          </div>
          <p v-if="!archived.length">暂无已删除项目</p>
        </div>
      </template>
      <div v-else-if="pending" class="ops-note">正在读取项目…</div>
      <div v-if="error" class="ops-note failure" role="alert">
        {{ error }}
        <a-button v-if="!ready" type="link" @click="run(load)">重试</a-button>
      </div>
    </section>
  </a-modal>
</template>
<style scoped>
.manager {
  display: grid;
  gap: var(--lg);
  padding-block: var(--gap);
  color: var(--ink);
}
.manager .ant-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--sm);
}
.summary {
  background: var(--wash);
  border-radius: var(--op-round);
  padding: var(--pad);
}
.manager strong,
.manager b {
  overflow-wrap: anywhere;
}
.manager small,
.status-text {
  display: block;
  font-size: var(--small);
  color: var(--secondary);
}
.summary > svg,
.item > svg {
  color: var(--accent);
  flex: none;
}
.sections {
  gap: var(--xl);
  border-bottom: thin solid var(--line);
}
.sections button {
  border-radius: 0;
  padding: 0 0 var(--gap);
  border-bottom: var(--sm) solid transparent;
}
.sections button[aria-pressed="true"] {
  color: var(--accent);
  border-color: var(--accent);
  font-weight: 600;
}
.list {
  max-height: min(42vh, calc(var(--head) * 7));
  overflow: auto;
}
.item {
  padding: var(--gap) var(--sm);
  min-height: var(--head);
}
.item + .item,
.bottom {
  border-top: thin solid var(--grid);
}
.bottom {
  padding-top: var(--pad);
}
.list p {
  text-align: center;
  margin: var(--xl);
  color: var(--secondary);
}
.saved {
  color: var(--green);
}
</style>
