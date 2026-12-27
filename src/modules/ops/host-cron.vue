<script setup lang="ts">
import { ref, computed, onMounted } from "vue";
import { Modal as AModal, Input as AInput } from "ant-design-vue";
import { api } from "../../api/client";
import { mask, isSensitiveName } from "../../api/privacy";
import { message } from "ant-design-vue";
import { preview } from "./docker-client";
import { copyText } from "../../api/clipboard";
type Job = { number: number; schedule: string; command: string | null };
const props = defineProps<{ session: string; target: string }>();
const data = ref<{ revision: string; jobs: Job[]; omitted: number }>(),
  query = ref(""),
  draft = ref<Job & { command: string }>(),
  original = ref(""),
  busy = ref(false),
  error = ref("");
const jobs = computed(() =>
  data.value?.jobs.filter((j) =>
    (j.schedule + " " + (j.command || ""))
      .toLowerCase()
      .includes(query.value.toLowerCase()),
  ),
);
async function load() {
  if (busy.value) return;
  data.value = undefined;
  error.value = "";
  busy.value = true;
  try {
    data.value = await api("ssh_host", {
      action: "crontab",
      unit: "",
      session: props.session,
    });
  } catch (e) {
    error.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
function edit(j: Job) {
  draft.value = { ...j, command: j.command ?? "" };
  original.value = j.number ? j.schedule + " " + j.command : "";
}
const line = computed(() => {
  const s = draft.value?.schedule.trim() || "",
    command = draft.value?.command?.trim() || "";
  const ok =
    /^@(daily|weekly|monthly|annually|yearly|reboot|midnight|hourly)$/.test(
      s,
    ) || /^[\dA-Za-z*,/-]+(?: +[\dA-Za-z*,/-]+){4}$/.test(s);
  if (
    !ok ||
    !command ||
    isSensitiveName(command) ||
    mask(command) !== command ||
    /[\p{Cc}]/u.test(command)
  )
    return "";
  return s + " " + command;
});
async function submit(remove: boolean) {
  const task = draft.value,
    revision = data.value?.revision,
    session = props.session;
  if (!task || !revision || busy.value || (!remove && !line.value)) return;
  const next = remove ? "" : line.value;
  const unit = JSON.stringify({
    number: task.number,
    line: next,
    revision,
    remove,
  });
  if (
    !(await preview(
      remove ? "删除定时任务" : "安装定时任务",
      [
        props.target,
        original.value,
        next || "删除这行",
        "原表将备份到远端 ~/.opshub-cron/",
      ].join("\n"),
    )) ||
    props.session !== session
  )
    return;
  busy.value = true;
  try {
    const result = await api<{ backup: string }>("ssh_host", {
      action: "cronSave",
      unit,
      session,
    });
    message.success("任务表已核对，备份在 " + result.backup);
    draft.value = undefined;
  } catch (e) {
    message.error(mask(String(e)));
    return;
  } finally {
    busy.value = false;
  }
  await load();
}
onMounted(load);
</script>
<template>
  <section aria-label="定时任务">
    <header class="op-line">
      <b>Crontab · {{ mask(target) }}</b
      ><span class="spacer" /><a-input
        v-model:value="query"
        placeholder="筛选计划或命令"
      /><button @click="load" :disabled="busy">刷新</button
      ><button @click="edit({ number: 0, schedule: '0 0 * * *', command: '' })">
        新增草稿
      </button>
    </header>
    <p v-if="busy">读取中…</p>
    <p v-else-if="error" role="alert">{{ error }}</p>
    <template v-if="data"
      ><p>
        当前用户 · {{ data.jobs.length }} 条任务 · 略过
        {{ data.omitted }} 行环境配置或不支持的格式。执行时间以主机配置为准。
      </p>
      <div class="op-line" v-for="j in jobs" :key="j.number">
        <small>第 {{ j.number }} 行</small><code>{{ j.schedule }}</code
        ><code class="op-grow">{{
          j.command ? mask(j.command) : "敏感命令已隐藏"
        }}</code
        ><button v-if="j.command" @click="edit(j)">编辑草稿</button>
      </div>
    </template>
    <a-modal
      :open="!!draft"
      title="定时任务草稿"
      ok-text="复制任务行"
      :ok-button-props="{ disabled: !line }"
      cancel-text="取消"
      @ok="copyText(line)"
      @cancel="draft = undefined"
    >
      <template v-if="draft"
        ><label
          >分 时 日 月 星期<a-input v-model:value="draft.schedule" /></label
        ><label
          >命令<a-input v-model:value="draft.command" placeholder="单行命令"
        /></label>
        <p v-if="original">原任务 · {{ mask(original) }}</p>
        <p>{{ line || "请填写五段表达式和非敏感命令" }}</p>
        <p>
          请核对主机、时间范围和命令。保存需要 Python 3.7+，不会立即运行命令。
        </p>
        <button
          v-if="draft.number"
          :disabled="busy || !data?.revision"
          @click="submit(true)"
        >
          删除任务
        </button>
        <button
          :disabled="busy || !line || !data?.revision || line === original"
          @click="submit(false)"
        >
          预览并保存
        </button></template
      >
    </a-modal>
  </section>
</template>
<style scoped>
section {
  padding: var(--pad);
  height: 100%;
  overflow: auto;
}
.op-line {
  padding-block: var(--gap);
  border-bottom: 1px solid var(--line);
}
.ant-input {
  max-width: var(--op-input);
}
p,
small {
  color: var(--secondary);
}
[role="alert"] {
  color: var(--red);
}
button {
  color: var(--accent);
}
code {
  overflow-wrap: anywhere;
}
label {
  display: block;
  margin-bottom: var(--pad);
}
</style>
