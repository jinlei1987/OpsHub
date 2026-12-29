<script setup lang="ts">
import type { ProjectSaveResult } from "../../api/project-access";
import { computed, ref, watch } from "vue";
import {
  Button as AButton,
  Modal as AModal,
  Input as AInput,
  InputPassword as AInputPassword,
  InputNumber as AInputNumber,
  Select as ASelect,
  Checkbox as ACheckbox,
} from "ant-design-vue";
import SshImport from "./ssh-import.vue";
import ProjectManager from "./project-manager.vue";
import { useProjectResources } from "../../stores/project-resources";
import ProjectPicker from "./ProjectPicker.vue";
import ProjectCreator from "./ProjectCreator.vue";
import BastionFields from "../BastionFields.vue";
import {
  api,
  desktop,
  windows,
  names,
  credentialStore,
  isXshellTarget,
  type Binding,
} from "../../api/client";
import { mask } from "../../api/privacy";
import { useWorkspace } from "../../stores/workspace";
import { labels, useOps, blank } from "../../stores/ops";
const hub = useOps(),
  ws = useWorkspace();
const { group } = useProjectResources();
const blocked = computed(() => group.value.filter((r) => r.busy));
const error = ref(""),
  name = ref(""),
  project = ref(""),
  pending = ref(false),
  secret = ref(""),
  forget = ref(false);
const form = ref(blank("ssh", "", "dev"));
const rememberPlink = ref(false);
const reusePlink = computed(() => {
  const old = hub.editing;
  return old?.plink && old.hasKey && old.user === form.value.user &&
    old.bastion?.targetId === form.value.bastion?.targetId;
});
const mode = ref(hub.dialog);
const copying = computed(() => hub.dialog === "copy");
const copyPasswordFrom = computed(() => {
  const f = form.value;
  if (!copying.value || !f.plink || f.bastion?.source !== "tianyue-win") return;
  const source = hub.state.assets.find((a) => a.id === hub.copySourceId);
  if (source?.plink && source.hasKey && source.user === f.user &&
      source.env === f.env && source.project === hub.projectScope(f.project))
    return source.id;
});
const useCopiedPassword = computed(() =>
  rememberPlink.value && !secret.value ? copyPasswordFrom.value : undefined,
);
const initialProject = ref("");
function disconnectDatabase(id: string) {
  const c = ws.saved.find((c) => c.id === id);
  if (c) {
    hub.dialog = "";
    ws.disconnect(c);
  }
}
const title = computed(() =>
  mode.value === "asset"
    ? copying.value ? "复制 SSH 主机" : (form.value.id ? "编辑" : "添加") + labels[form.value.kind]
    : mode.value === "move"
      ? "移动项目资源"
      : "重命名项目",
);
const viaBastion = ref(false);
const hosts = computed(() =>
  hub.state.assets
    .filter(
      (a) =>
        a.kind === "ssh" &&
        !a.plink &&
        a.project === hub.projectScope(form.value.project) &&
        a.env === form.value.env &&
        !!a.bastion === viaBastion.value,
    )
    .map((a) => ({
      value: a.id,
      label: mask(a.name + " · " + (a.bastion?.asset || a.host)),
    })),
);
const environments = Object.entries(names).map(([value, label]) => ({
  label,
  value,
}));
watch(
  () => hub.dialog,
  () => {
    if (!hub.dialog) {
      secret.value = "";
      rememberPlink.value = false;
      hub.copySourceId = "";
      return;
    }
    initialProject.value = hub.project;
    mode.value = copying.value ? "asset" : hub.dialog;
    name.value = mode.value === "rename" ? hub.title : "";
    project.value = mode.value === "move" ? "" : hub.project;
    if (hub.editing)
      form.value = {
        ...hub.editing,
        ssh: hub.editing.ssh ? { ...hub.editing.ssh } : undefined,
      };
    testResult.value = "";
    rememberPlink.value = !!(form.value.plink && form.value.hasKey) || !!copyPasswordFrom.value;
    secret.value = "";
    viaBastion.value = hub.assets.some(
      (a) => a.id === form.value.via && !!a.bastion,
    );
    forget.value = false;
    error.value = "";
  },
);
const jumps = computed(() =>
  hub.state.assets
    .filter(
      (a) =>
        a.kind === "ssh" &&
        a.ssh &&
        (!form.value.id || a.ssh.jump !== form.value.id) &&
        a.id !== form.value.id &&
        a.project === hub.projectScope(form.value.project) &&
        a.env === form.value.env,
    )
    .map((a) => ({
      value: a.id,
      label:
        mask(a.name) +
        (hub.shells.some((s) => s.assetId === a.id)
          ? " · 在线"
          : " · 请先连接"),
    })),
);
const testResult = ref("");
const authMethods = computed(() => [
  ...(windows && form.value.bastion?.source === "tianyue-win"
    ? [{ value: "plink", label: "Plink · 交互登录" }]
    : []),
  { value: "password", label: "密码" },
  { value: "key", label: "指定私钥" },
  { value: "system", label: "系统 OpenSSH · 交互登录" },
]);
function changeAuth(mode: string) {
  const jump = form.value.ssh?.jump;
  if (mode === "system" && jump) {
    error.value = "系统 OpenSSH 不支持此跳板设置，请先明确选择直连";
    return;
  }
  form.value.plink = mode === "plink" ? true : undefined;
  rememberPlink.value = mode === "plink" && !!reusePlink.value;
  form.value.ssh =
    mode === "system" || mode === "plink"
      ? undefined
      : {
          mode: mode === "key" ? "key" : "password",
          jump,
          keyPath: "",
          remember: true,
          reconnect: true,
        };
  secret.value = "";
  forget.value = false;
}
watch(
  () => [JSON.stringify(form.value), secret.value, forget.value],
  () => {
    testResult.value = "";
    error.value = "";
  },
);
watch(
  () =>
    [
      form.value.host,
      form.value.port,
      form.value.user,
      form.value.ssh?.keyPath,
      form.value.ssh?.jump,
      form.value.bastion?.targetId,
      form.value.project,
      form.value.env,
    ].join("|"),
  () => {
    secret.value = "";
  },
);
async function pickKey() {
  try {
    const current = form.value.ssh;
    const path = await api<string | null>("ssh_key_file");
    if (path && current && current === form.value.ssh) current.keyPath = path;
  } catch (e) {
    error.value = String(e);
  }
}
async function testHost() {
  if (pending.value || !validProject.value) return;
  pending.value = true;
  error.value = "";
  testResult.value = "";
  try {
    const { hasKey, ...asset } = form.value;
    const fingerprint = await api<string>("ssh_test", {
      asset: { ...asset, name: asset.name.trim() || asset.host },
      secret: secret.value,
      forget: forget.value,
    });
    testResult.value = "认证成功" + (fingerprint ? " · " + fingerprint : "");
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = false;
  }
}
function setBastion(b?: Binding) {
  const f = form.value;
  if (f.bastion?.targetId !== b?.targetId) secret.value = "";
  if (f.kind === "ssh") {
    if (b && f.ssh) f.ssh.jump = "";
    if (b?.source === "tianyue-win" && windows && !f.id && f.bastion?.source !== b.source) {
      changeAuth("plink");
    } else if (f.plink && b?.source !== "tianyue-win") {
      changeAuth("password");
    }
    f.host = b ? "127.0.0.1" : "";
    f.port = b ? 0 : 22;
  } else if (!b || !f.bastion || b.service !== f.bastion.service) {
    f.endpoint = b
      ? (b.service.toLowerCase() === "https" ? "https" : "http") +
        "://127.0.0.1/" +
        (f.provider === "openai" ? "v1" : "")
      : f.provider === "ollama"
        ? "http://127.0.0.1:11434"
        : "";
  }
  f.bastion = b;
  error.value = "";
}
function updateProvider() {
  form.value.bastion = undefined;
  form.value.endpoint =
    form.value.provider === "ollama" ? "http://127.0.0.1:11434" : "";
  form.value.model = "";
  secret.value = "";
}
const needsProject = computed(
  () => mode.value === "asset" && !form.value.id && form.value.kind !== "model",
);
const invalidJump = computed(
  () =>
    mode.value === "asset" &&
    !!form.value.ssh?.jump &&
    !jumps.value.some((v) => v.value === form.value.ssh?.jump),
);
const validProject = computed(
  () =>
    !invalidJump.value &&
    (mode.value === "move"
      ? hub.hasProject(project.value) &&
        hub.projectScope(project.value) !== hub.project &&
        !!group.value.length &&
        !blocked.value.length
      : !needsProject.value || hub.hasProject(form.value.project)),
);
function chooseProject(id: string) {
  if (id !== form.value.project) form.value.via = "";
  form.value.project = id;
  error.value = "";
}
async function submit() {
  if (pending.value || hub.projectPrompt || !validProject.value) return;
  if (mode.value !== "asset" && initialProject.value !== hub.project) {
    error.value = "当前项目已更换，请重新打开";
    return;
  }
  if (!desktop) {
    error.value = "请在桌面客户端中管理项目与资源";
    return;
  }
  pending.value = true;
  error.value = "";
  try {
    if (mode.value === "move") {
      const rows = group.value;
      await api("project_link", {
        connection: hub.moving,
        source: hub.project,
        project: project.value,
        members: rows.map((r) => r.id),
      });
      for (const r of rows)
        if (r.kind === "database") ws.resetConnection(r.id, true);
      await ws.inventory();
      hub.overview(hub.projectScope(project.value));
    } else if (mode.value === "asset") {
      const { hasKey, ...asset } = form.value;
      if (asset.ssh) asset.ssh = { ...asset.ssh };
      if (asset.bastion && !asset.bastion.session)
        throw Error("请先选择堡垒机中已打开的服务");
      if (asset.kind === "docker" && viaBastion.value && !asset.via)
        throw Error("请选择通过堡垒机连接的 SSH 主机");
      asset.name = asset.name.trim();
      asset.endpoint = asset.endpoint.trim();
      if (asset.plink && rememberPlink.value && !secret.value && !reusePlink.value && !useCopiedPassword.value)
        throw Error("请为当前天玥会话和账号输入 SSH 密码");
      const id = await api<string>("asset_save", {
        asset,
        copyPasswordFrom: useCopiedPassword.value,
        secret: asset.plink && !rememberPlink.value ? "" : secret.value,
        forget: asset.plink ? !rememberPlink.value : forget.value,
      });
      secret.value = "";
      await ws.inventory();
      const a = hub.state.assets.find((v) => v.id === id);
      if (!a) throw Error("资源已保存，请刷新列表");
      if (a.plink) hub.openTerminal(a);
      else hub.open(a);
    } else {
      const { id } = await api<ProjectSaveResult>("project_save", {
        id: hub.project,
        name: name.value.trim(),
      });
      await ws.inventory();
      hub.overview(id);
    }
    hub.dialog = "";
  } catch (e) {
    error.value = String(e);
  } finally {
    pending.value = false;
  }
}
</script>
<template>
  <a-modal
    centered
    :open="!!hub.dialog"
    :title="title"
    :keyboard="!hub.projectPrompt"
    :ok-button-props="{ disabled: !validProject || !!hub.projectPrompt }"
    :confirm-loading="pending"
    :ok-text="mode === 'move' ? '确认移动' : mode === 'asset' && form.plink ? '保存并打开终端' : '保存'"
    :closable="!pending"
    :mask-closable="false"
    :cancel-button-props="{ disabled: pending }"
    @cancel="!pending && (hub.dialog = '')"
    @ok="submit"
  >
    <div class="ops-form" :inert="pending || undefined">
      <template v-if="mode === 'asset'">
        <ProjectPicker
          v-if="needsProject"
          class="wide"
          :model-value="form.project"
          :disabled="pending"
          @update:model-value="chooseProject"
        />
        <label v-else-if="form.kind === 'model' && !form.id" class="wide"
          >所属项目
          <a-select
            v-model:value="form.project"
            :options="
              hub.projects.map((p) => ({
                value: p.id,
                label: mask(hub.modelProjectName(p.id)),
              }))
            "
          />
        </label>
        <div v-else class="ops-note">
          所属项目　{{
            mask(
              form.kind === "model"
                ? hub.modelProjectName(form.project)
                : hub.projectName(form.project),
            )
          }}
        </div>
        <label
          >资源名称<a-input
            aria-label="资源名称"
            v-model:value="form.name"
            :maxlength="64"
            placeholder="输入便于识别的名称"
        /></label>
        <label
          >环境<a-select
            v-model:value="form.env"
            :disabled="!!form.id"
            :options="environments"
            @change="form.via = ''"
        /></label>
        <BastionFields
          v-if="hub.dialog && form.kind === 'ssh'"
          :kind="form.kind"
          :disabled="pending"
          :model-value="form.bastion"
          @update:model-value="setBastion"
        />
        <template v-if="form.kind === 'ssh'"
          ><small v-if="copying" class="wide">
            <template v-if="useCopiedPassword">
              请核对天玥会话。保存后将用原主机的密码登录所选主机，副本密码独立加密保存。
            </template>
            <template v-else-if="form.plink && rememberPlink && !secret">
              仅同项目、同环境、同账号可沿用原密码。请为副本输入 SSH 密码。
            </template>
            <template v-else>
              不复制原密码、私钥和主机指纹。{{ form.bastion ? "请核对堡垒机服务。" : "请核对主机地址和账号。" }}
            </template>
          </small>
          <SshImport
            v-else-if="!form.id"
            :project="form.project"
            :env="form.env"
            @done="hub.dialog = ''"
          />
          <label v-if="!form.bastion"
            >主机<a-input
              aria-label="SSH 主机地址"
              v-model:value="form.host"
              placeholder="主机名或 IPv4"
          /></label>
          <label v-if="!form.bastion"
            >端口<a-input-number
              style="width: 100%"
              v-model:value="form.port"
              :min="1"
              :max="65535"
              :precision="0"
          /></label>
          <label class="wide" v-if="form.ssh && !form.bastion"
            >SSH 跳板机 · 最多六级
            <a-select
              :value="invalidJump ? undefined : form.ssh.jump || ''"
              placeholder="跳板机不在当前环境，请重新选择"
              :options="[{ value: '', label: '直连' }, ...jumps]"
              @change="
                (v: any) => {
                  if (form.ssh) form.ssh.jump = String(v);
                }
              "
            />
          </label>
          <label :class="{ wide: form.ssh?.mode !== 'key' }"
            >认证方式<a-select
              aria-label="认证方式"
              :options="authMethods"
              :value="form.plink ? 'plink' : form.ssh?.mode || 'system'"
              @change="(v) => changeAuth(String(v))"
          /></label>
          <label v-if="form.ssh?.mode === 'key'"
            >私钥文件
            <div class="op-line">
              <a-input
                readonly
                :value="form.ssh.keyPath.split(/[\\/]/).pop()"
                placeholder="选择本机私钥，不复制文件"
              /><a-button @click="pickKey">选择私钥</a-button>
            </div>
          </label>
          <label :class="{ wide: !form.ssh && !rememberPlink }"
            >用户名<a-input
              aria-label="SSH 用户名"
              v-model:value="form.user"
              placeholder="远端登录用户"
          /></label>
          <template v-if="form.ssh">
            <label
              >{{ form.ssh.mode === "key" ? "私钥口令" : "登录密码"
              }}<a-input-password
                autocomplete="new-password"
                v-model:value="secret"
                :placeholder="
                  form.hasKey && !forget
                    ? '目标和账号不变时留空沿用'
                    : form.ssh.mode === 'key'
                      ? '未加密私钥可留空'
                      : '请输入 SSH 密码'
                "
            /></label>
            <div class="wide op-line">
              <a-checkbox v-model:checked="form.ssh.remember"
                >长期记住（{{ credentialStore }}）</a-checkbox
              >
              <a-checkbox v-model:checked="form.ssh.reconnect"
                >断线自动重连</a-checkbox
              >
            </div>
            <a-checkbox
              v-if="form.hasKey && form.ssh.mode === 'key'"
              class="wide"
              v-model:checked="forget"
              >不沿用原口令</a-checkbox
            >
          </template>
          <template v-if="form.plink">
            <label v-if="rememberPlink">
              登录密码
              <a-input-password
                aria-label="Plink 登录密码"
                autocomplete="new-password"
                v-model:value="secret"
                :placeholder="copyPasswordFrom ? '留空沿用原主机密码' : reusePlink ? '留空沿用已保存密码' : '请输入 SSH 密码'"
              />
            </label>
            <a-checkbox class="wide" v-model:checked="rememberPlink" @change="secret = ''">
              记住密码并自动登录（{{ credentialStore }}）
            </a-checkbox>
            <small class="wide">
              保持原会话在线。首次连接或指纹变化时，请核实后再确认。
              {{ !rememberPlink ? "在终端中手动输入密码。" : isXshellTarget(form.bastion)
                ? "同一目标换端口后沿用已保存的密码。"
                : "只绑定当前会话。旧版 Xshell 主机可在下次连接时核对并升级绑定。" }}
            </small>
          </template>
          <div v-else class="wide op-line">
            <a-button :disabled="!validProject" @click="testHost"
              >测试连接</a-button
            >
            <small class="op-grow ssh-result">{{
              testResult ||
              (form.ssh
                ? "保存前会验证登录。请先核对主机指纹。"
                : "按系统默认密钥测试，交互登录可在终端输入密码。")
            }}</small>
          </div>
          <small
            class="wide"
            v-if="hub.editing?.hasKey && (form.plink ? !rememberPlink : !form.ssh?.remember || forget)"
            >保存后会移除原有 SSH 凭据。</small
          >
        </template>
        <template v-if="form.kind === 'docker'">
          <a-checkbox
            class="wide"
            v-model:checked="viaBastion"
            @change="form.via = ''"
            >通过堡垒机</a-checkbox
          >
          <div v-if="viaBastion" class="ops-note">
            沿用同项目、同环境 SSH 主机的堡垒机配置，自动识别 127.0.0.1
            的转发端口。{{
              hosts.length ? "" : "请先添加通过堡垒机连接的 SSH 主机。"
            }}
          </div>
          <label class="wide"
            >Docker 主机<a-select
              @change="(v) => (form.via = String(v))"
              :options="
                viaBastion
                  ? hosts
                  : [{ value: '', label: '本机 Docker' }, ...hosts]
              "
              :value="form.via || (viaBastion ? undefined : '')"
              placeholder="选择 SSH 主机"
          /></label>
          <div v-if="!viaBastion || form.via" class="ops-note">
            {{
              form.via
                ? hub.assets.find((a) => a.id === form.via)?.ssh
                  ? "优先复用该主机已验证的 SSH 连接。远端需安装 Docker CLI 并允许此账号访问引擎。"
                  : "系统 SSH 需已核对指纹和免交互密钥认证。远端需安装 Docker CLI。"
                : "使用本机 Docker CLI 和本地引擎。也可先添加同项目、同环境的 SSH 主机。"
            }}
          </div>
        </template>
        <template v-if="form.kind === 'model'">
          <label class="wide"
            >接口类型<a-select
              v-model:value="form.provider"
              :options="[
                { label: 'OpenAI 兼容', value: 'openai' },
                { label: 'Ollama', value: 'ollama' },
              ]"
              @change="updateProvider"
          /></label>
          <BastionFields
            v-if="hub.dialog"
            :kind="form.provider"
            :disabled="pending"
            :model-value="form.bastion"
            @update:model-value="setBastion"
          />
          <label class="wide" v-if="form.bastion"
            >接口路径<a-input
              :addon-before="
                form.endpoint.startsWith('https:')
                  ? 'https://127.0.0.1/'
                  : 'http://127.0.0.1/'
              "
              aria-label="接口路径"
              :value="form.endpoint.split('/').slice(3).join('/')"
              @update:value="
                (v) => {
                  form.endpoint =
                    form.endpoint.split('/').slice(0, 3).join('/') +
                    '/' +
                    String(v).replace(/^\/+/, '');
                  secret = '';
                }
              "
          /></label>
          <label v-else class="wide"
            >服务地址<a-input
              aria-label="服务地址"
              v-model:value="form.endpoint"
              :placeholder="
                form.provider === 'openai'
                  ? 'https://example.com/v1'
                  : 'http://127.0.0.1:11434'
              "
          /></label>
          <label class="wide"
            >默认模型<a-input
              v-model:value="form.model"
              aria-label="默认模型"
              placeholder="可留空，保存后测试并选择模型"
          /></label>
          <label class="wide"
            >API Key<a-input-password
              autocomplete="new-password"
              v-model:value="secret"
              :disabled="forget"
              :placeholder="
                form.hasKey
                  ? '地址不变时留空沿用原密钥'
                  : '可选，使用项目密码加密'
              "
          /></label>
          <a-checkbox
            v-if="form.hasKey"
            class="wide"
            v-model:checked="forget"
            @change="secret = ''"
            >移除原密钥，改为无密钥访问</a-checkbox
          >
          <div class="ops-note">
            测试仅获取模型列表。对话只发送本标签中手动提交的内容和回复。{{
              form.endpoint.startsWith("http://")
                ? "此地址使用明文 HTTP，请勿发送敏感内容。"
                : ""
            }}
          </div>
        </template>
      </template>
      <template v-else-if="mode === 'move'">
        <div class="wide">
          <strong
            >从「{{ mask(hub.title) }}」移动 {{ group.length }} 项资源</strong
          >
          <div class="move-list">
            <div v-for="r in group" :key="r.id" class="op-line">
              <span class="op-grow">{{ mask(r.name) }}</span><small
                >{{ r.type }} · {{ r.environment }}</small
              >
              <a-button
                v-if="r.kind === 'database' && (r.busy || error)"
                type="link"
                size="small"
                @click="disconnectDatabase(r.id)"
                >断开连接</a-button
              >
            </div>
          </div>
        </div>
        <ProjectPicker
          :exclude="hub.project"
          v-model="project"
          class="wide"
          :disabled="pending"
          label="目标项目"
        />
        <div v-if="blocked.length" class="ops-note failure" role="alert">
          请先断开数据库或关闭相关标签页，再移动「{{
            blocked.map((r) => mask(r.name)).join("、")
          }}」。
        </div>
        <div v-else class="ops-note">
          {{
            group.length > 1 ? "同一 SSH 主机及关联资源将一起移动。" : ""
          }}确认后将解锁两个项目，用目标项目密钥重新加密已保存的凭据。环境和服务地址保持不变。
        </div>
      </template>
      <label v-else class="wide"
        >项目名称<a-input
          v-model:value="name"
          aria-label="项目名称"
          :maxlength="64"
          placeholder="例如 电商平台"
          @pressEnter="submit"
      /></label>
      <div v-if="error" class="ops-note failure wide" role="alert">
        {{ error }}
      </div>
    </div>
  </a-modal>
  <ProjectManager v-if="hub.managing" />
  <ProjectCreator v-if="hub.projectPrompt" />
</template>

<style scoped>
.move-list {
  max-height: var(--op-input);
  overflow: auto;
  margin-top: var(--gap);
}
.move-list .op-line {
  padding-block: var(--sm);
  border-bottom: thin solid var(--grid);
  overflow-wrap: anywhere;
}
.move-list small {
  color: var(--secondary);
}
.ssh-result {
  overflow-wrap: anywhere;
  color: var(--secondary);
}
</style>
