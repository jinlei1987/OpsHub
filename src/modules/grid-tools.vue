<script setup lang="ts">
import { computed, ref } from "vue";
import {
  Modal as AModal,
  Input as AInput,
  Popconfirm as APopconfirm,
  message,
} from "ant-design-vue";
import { useWorkspace, type GridPreset } from "../stores/workspace";
import { useOps } from "../stores/ops";
import { api } from "../api/client";
import { mask, safeDraft } from "../api/privacy";
type Layout = Pick<GridPreset, "hidden" | "order" | "fixed">;
const props = defineProps<{ layout: Layout }>();
const emit = defineEmits<{ apply: [layout: Layout] }>();
const ws = useWorkspace(),
  hub = useOps(),
  open = ref(false),
  name = ref(""),
  busy = ref(false);
const target = computed(() =>
  JSON.stringify([hub.owner(ws.current.id), ws.current.profile]),
);
const list = computed(() =>
  ws.presets.filter(
    (p) =>
      p.id === ws.current.id &&
      p.object === ws.tab?.object &&
      p.target === target.value,
  ),
);
const back = computed(() => ws.tabs.find((t) => t.key === ws.tab?.sourceTab));
function save() {
  const t = ws.tab,
    n = name.value.trim();
  if (!t?.object || !t.result || t.running) return;
  const rules = t.fieldFilter || [];
  if (
    !n ||
    !safeDraft(n) ||
    rules.some(
      (r) =>
        !safeDraft(r.col) || !safeDraft(r.value) || r.value.includes("****"),
    )
  )
    return message.warning("请填写名称，敏感筛选条件不能保存");
  if (list.value.some((p) => p.name === n) || list.value.length >= 30)
    return message.warning("名称重复或已达到每表 30 个方案的上限");
  const { hidden, fixed, order } = props.layout;
  ws.presets.push({
    id: t.id,
    target: target.value,
    object: t.object,
    name: n,
    columns: [...t.result.columns],
    rules: rules.map((v) => ({ ...v })),
    any: !!t.matchAny,
    sorts: (t.sorts || []).map((v) => ({ ...v })),
    hidden: [...hidden],
    fixed: [...fixed],
    order: [...order],
  });
  name.value = "";
}
function apply(p: GridPreset) {
  const t = ws.tab;
  if (!t?.result || t.running || !list.value.includes(p)) return;
  if (JSON.stringify(t.result.columns) !== JSON.stringify(p.columns))
    return message.warning("列定义发生变化，请重新保存方案");
  t.fieldFilter = p.rules.map((v) => ({ ...v }));
  t.matchAny = p.any;
  t.sorts = p.sorts.map((v) => ({ ...v }));
  t.total = undefined;
  t.filter = "";
  t.selection = undefined;
  open.value = false;
  emit("apply", {
    hidden: [...p.hidden],
    fixed: [...p.fixed],
    order: [...p.order],
  });
}
const choices = ref<
  {
    label: string;
    object: string;
    rules: GridPreset["rules"];
    sourceTab: string;
  }[]
>([]);
function visit(choice: (typeof choices.value)[number]) {
  if (ws.tab?.key !== choice.sourceTab) return;
  choices.value = [];
  void ws.preview(ws.current, choice.object, false, choice);
}
async function follow(i: number, j: number, reverse = false) {
  const t = ws.tab,
    r = t?.result,
    p = ws.current.profile;
  if (!t?.object || !r || busy.value || !r.rows[i]) return;
  const parts = t.object.split("."),
    pg = p.kind === "postgres",
    schema =
      parts.length === 2 ? parts[0] : pg ? p.schema || "public" : p.database,
    table = parts.at(-1);
  busy.value = true;
  try {
    const data = await api<{ rows: string[][]; more: boolean }>("execute", {
      id: t.id,
      action: "relations",
      text: "",
      requestId: crypto.randomUUID(),
    });
    if (t !== ws.tab || r !== ws.tab.result) return;
    if (data.more || parts.length > 2)
      throw Error("外键元数据不完整，无法准确定位");
    const edges = data.rows
      .map((e) => (reverse ? [e[3], e[4], e[5], e[0], e[1], e[2], e[6]] : e))
      .filter((e) => e[0] === schema && e[1] === table && e[3] === schema);
    const links = edges
      .filter((e, k) =>
        reverse
          ? edges.findIndex((v) => v[4] === e[4] && v[6] === e[6]) === k
          : e[2] === r.columns[j],
      )
      .flatMap((e) => {
        const related = edges.filter((v) => v[6] === e[6] && v[4] === e[4]);
        if (
          reverse &&
          related.some((v) => {
            const value = r.rows[i][r.columns.indexOf(v[2])];
            return (
              value == null ||
              value.includes("*") ||
              !safeDraft(value) ||
              !safeDraft(v[5])
            );
          })
        )
          return [];
        const rules = related.map((v) => {
          const value = r.rows[i][r.columns.indexOf(v[2])];
          if (
            value == null ||
            value.includes("*") ||
            !safeDraft(value) ||
            !safeDraft(v[5])
          )
            throw Error("关联值为空或已脱敏");
          return { col: v[5], op: "=", value };
        });
        if (e.slice(3, 5).some((v) => v.includes(".") || !safeDraft(v)))
          throw Error("无法定位目标表");
        return {
          label: mask(e[4] + " · " + e[6]),
          object: pg ? schema + "." + e[4] : e[4],
          rules,
          sourceTab: t.key,
        };
      });
    if (!links.length)
      return message.info(
        reverse
          ? "没有可定位的同模式子表，请检查外键、空值与脱敏列"
          : "此字段没有同库同模式的可见外键",
      );
    if (links.length === 1) visit(links[0]);
    else choices.value = links;
  } catch (e) {
    message.warning(mask(String(e)));
  } finally {
    busy.value = false;
  }
}
defineExpose({ follow });
</script>
<template>
  <button v-if="back" @click="ws.activateTab(back.key)">返回来源</button>
  <button :disabled="!!ws.tab?.running || busy" @click="open = true">
    筛选方案
  </button>
  <AModal v-model:open="open" title="筛选方案" :footer="null">
    <div class="rules">
      <small
        >保存当前已应用的条件、排序与列布局。开启工作区保存后，方案随项目加密保存。</small
      >
      <div>
        <AInput
          v-model:value="name"
          :maxlength="50"
          placeholder="方案名称"
          @press-enter="save"
        /><button @click="save">保存当前方案</button>
      </div>
      <div v-for="p in list" :key="p.name">
        <button @click="apply(p)">
          {{ p.name }} · {{ p.rules.length }} 个条件</button
        ><APopconfirm
          title="确认移除此筛选方案？"
          @confirm="ws.presets = ws.presets.filter((v) => v !== p)"
          ><button>移除</button></APopconfirm
        >
      </div>
    </div>
  </AModal>
  <AModal
    :open="!!choices.length"
    title="选择关联表"
    :footer="null"
    @cancel="choices = []"
    ><button v-for="c in choices" :key="c.label" @click="visit(c)">
      {{ c.label }}
    </button></AModal
  >
</template>
