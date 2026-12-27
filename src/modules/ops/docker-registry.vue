<script setup lang="ts">
import { computed, ref, watch, onMounted } from "vue";
import {
  message,
  InputPassword as AInputPassword,
  Checkbox as ACheckbox,
  Input as AInput,
  Select as ASelect,
} from "ant-design-vue";
import { request, scrub, preview } from "./docker-client";
import { copyText } from "../../api/clipboard";
const props = defineProps<{ assetId: string; target: string }>();
const emit = defineEmits<{ busy: [state: boolean] }>();
const account = ref(""),
  credential = ref(""),
  authenticated = ref(false),
  notice = ref("");
const host = ref(""),
  path = ref(""),
  filter = ref(""),
  images = ref<string[][]>([]),
  tags = ref<string[]>([]),
  source = ref<string>(),
  version = ref(""),
  busy = ref(false),
  err = ref(""),
  more = ref(false),
  loaded = ref(false);
const options = computed(() =>
  images.value.map((r) => ({
    label: scrub(r[0] + ":" + r[1]),
    value: r[0] + ":" + r[1],
  })),
);
const visible = computed(() =>
  tags.value.filter((t) =>
    t.toLowerCase().includes(filter.value.trim().toLowerCase()),
  ),
);
const repository = computed(() => host.value.trim() + "/" + path.value.trim());
watch(host, () => {
  credential.value = account.value = "";
  authenticated.value = false;
});
watch([host, path, authenticated], () => {
  notice.value = "";
  tags.value = [];
  more.value = loaded.value = false;
  err.value = filter.value = "";
});
async function load(mode: "images" | "tags" | "next") {
  if (busy.value) return;
  busy.value = true;
  emit("busy", true);
  err.value = "";
  try {
    if (mode === "images") {
      images.value =
        (await request(props.assetId, "images")).rows?.filter(
          (r) => r[0] !== "<none>" && r[1] !== "<none>",
        ) || [];
      return;
    }
    if (mode === "tags") {
      tags.value = [];
      more.value = loaded.value = false;
    }
    const since = tags.value.at(-1) || "";
    const result = await request<{ tags: string[]; more: boolean }>(
      props.assetId,
      "registryTags",
      "",
      {
        name: host.value.trim(),
        image: path.value.trim(),
        authenticated: authenticated.value,
        since,
      },
    );
    const previous = tags.value.length;
    tags.value = [...new Set([...tags.value, ...result.tags])];
    loaded.value = true;
    more.value = result.more && tags.value.length > previous;
  } catch (e) {
    err.value = scrub(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
async function change(
  action: "registryLogin" | "registryLogout" | "registryPush",
) {
  if (busy.value) return;
  const name = host.value.trim(),
    image = path.value.trim(),
    tag = version.value.trim(),
    pathName = source.value;
  const revision = images.value.find(
    (r) => r[0] + ":" + r[1] === pathName,
  )?.[4];
  const login = action === "registryLogin",
    push = action === "registryPush";
  if (push && !revision) {
    err.value = "请重新选择源镜像";
    return;
  }
  const options = {
    name,
    image,
    ...(login
      ? { account: account.value, credential: credential.value }
      : push
        ? { tag, path: pathName, revision, authenticated: authenticated.value }
        : {}),
  };
  const detail = push
    ? [
        props.target,
        pathName + " → " + name + "/" + image + ":" + tag,
        revision,
        "同名版本可能被覆盖，本机保留新标签。",
        authenticated.value
          ? "凭据将交给所选引擎，请核实主机可信。"
          : "匿名推送",
      ].join("\n")
    : props.target +
      " · " +
      name +
      (login
        ? "\n通过 HTTPS 验证后覆盖本项目当前引擎的仓库凭据。"
        : "\n仅移除本机保存的仓库凭据。");
  busy.value = true;
  emit("busy", true);
  err.value = notice.value = "";
  try {
    if (
      !(await preview(
        push ? "确认推送目标" : login ? "验证并保存仓库凭据" : "移除仓库凭据",
        detail,
      ))
    )
      return;
    const result = await request<{ cancelled?: boolean; digest?: string }>(
      props.assetId,
      action,
      "",
      options,
    );
    if (result.cancelled) return;
    if (push) {
      notice.value = "推送成功 · " + result.digest;
      return;
    }
    authenticated.value = login;
    credential.value = account.value = "";
    message.success(login ? "仓库凭据已加密保存" : "本机凭据已移除");
  } catch (e) {
    err.value = scrub(String(e));
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
onMounted(() => load("images"));
</script>
<template>
  <section aria-label="镜像仓库">
    <b>镜像仓库 · {{ scrub(target) }}</b>
    <p>
      HTTPS Registry V2 · 默认匿名。私有仓库支持 Basic
      认证，凭据按项目、环境和引擎加密保存。
    </p>
    <div class="op-line">
      <a-input
        :disabled="busy"
        v-model:value="host"
        placeholder="仓库主机，例如 registry.example.com"
      /><a-input
        :disabled="busy"
        v-model:value="path"
        placeholder="镜像路径，例如 team/api"
      /><button @click="load('tags')" :disabled="busy || !host || !path">
        读取标签
      </button>
    </div>
    <div class="op-line">
      <a-checkbox v-model:checked="authenticated" :disabled="busy"
        >使用已保存凭据</a-checkbox
      >
      <button
        :disabled="busy || !host || !path"
        @click="change('registryLogout')"
      >
        移除凭据
      </button>
    </div>
    <div class="op-line">
      <a-input
        v-model:value="account"
        :disabled="busy"
        placeholder="仓库账号"
        autocomplete="off"
      />
      <a-input-password
        v-model:value="credential"
        :disabled="busy"
        placeholder="仓库密码或访问令牌"
        autocomplete="new-password"
      />
      <button
        :disabled="busy || !host || !path || !account || !credential"
        @click="change('registryLogin')"
      >
        验证并保存
      </button>
    </div>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="err" role="alert">{{ err }}</p>
    <p v-if="busy">正在处理…</p>
    <template v-if="loaded"
      ><a-input v-model:value="filter" placeholder="筛选已加载的标签" />
      <p>已加载 {{ tags.length }} 个标签</p>
      <div class="tags">
        <button
          v-for="tag in visible"
          :key="tag"
          title="复制镜像地址"
          @click="copyText(repository + ':' + tag)"
        >
          {{ scrub(tag) }}
        </button>
      </div>
      <button v-if="more" :disabled="busy" @click="load('next')">
        继续加载标签
      </button></template
    >
    <h4>推送目标预览</h4>
    <div class="op-line">
      <a-select
        v-model:value="source"
        :disabled="busy"
        show-search
        :options="options"
        placeholder="选择引擎镜像"
      /><a-input
        v-model:value="version"
        :disabled="busy"
        placeholder="目标标签"
      />
      <button
        :disabled="busy || !host || !path || !source || !version"
        @click="change('registryPush')"
      >
        预览推送
      </button>
    </div>
    <p v-if="source && host && path && version">
      {{ scrub(source) }} → {{ scrub(repository + ":" + version) }} ·
      {{
        tags.includes(version)
          ? "已加载的标签中有同名版本"
          : "请在推送前核对远端版本"
      }}。
    </p>
  </section>
</template>
<style scoped>
section {
  padding: var(--lg);
  overflow: auto;
  flex: 1;
  min-height: 0;
}
p,
h4,
.op-line {
  margin-block: var(--pad);
}
p {
  color: var(--secondary);
}
[role="alert"] {
  color: var(--red);
}
.ant-select,
.ant-input {
  flex: 1;
  min-width: 0;
}
button {
  color: var(--accent);
  white-space: nowrap;
}
.tags {
  display: flex;
  gap: var(--gap);
  flex-wrap: wrap;
}
.tags button {
  padding: var(--gap);
  background: var(--wash);
  border-radius: var(--radius);
}
</style>
