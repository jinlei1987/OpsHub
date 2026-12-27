<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  Drawer as ADrawer,
  Input as AInput,
  Pagination as APagination,
  message,
} from "ant-design-vue";
import { Search } from "lucide-vue-next";
import { api, type Connection } from "../api/client";
import { parentId } from "../api/database-scope";
import { mask, safeDraft } from "../api/privacy";
import { useWorkspace } from "../stores/workspace";
import { useOps } from "../stores/ops";
import DatabaseReview from "./database-review.vue";
import Administration from "./administration.vue";
import SchemaMap from "./schema-map.vue";
import { unlocked } from "../api/project-access";
import ValueSearch from "./value-search.vue";
import ResultCompare from "./result-compare.vue";
const ws = useWorkspace(),
  hub = useOps();
const open = ref(false),
  mode = ref("对象搜索"),
  term = ref(""),
  scope = ref(""),
  busy = ref(""),
  page = ref(1),
  warnings = ref<string[]>([]);
const root = computed(() => ws.resolve(parentId(ws.current.id)));
const dbs = computed(() =>
  root.value &&
  root.value.id !== "demo" &&
  ["mysql", "postgres"].includes(root.value.profile.kind)
    ? ws.databases(root.value)
    : [],
);
const modes = computed(() =>
  dbs.value.length
    ? [
        "对象搜索",
        "结构同步",
        "容量分析",
        "内容搜索",
        "结果对比",
        "视图设计",
        "账号管理",
        "用户与权限",
        "数据字典与 ER 图",
      ]
    : ["结果对比"],
);
const rows = ref<{ db: Connection; fields: string[] }[]>([]);
let generation = 0;
function stop() {
  generation++;
  if (busy.value) void api("cancel", { requestId: busy.value }).catch(() => {});
  busy.value = "";
}
function clear() {
  stop();
  rows.value = [];
  warnings.value = [];
  page.value = 1;
}
watch([() => ws.current.id, () => hub.project, () => hub.page], () => {
  open.value = false;
});
watch(
  () => unlocked.has(hub.project),
  (v) => {
    if (!v) open.value = false;
  },
);
const chosen = computed(
  () => dbs.value.find((c) => c.id === scope.value) || dbs.value[0],
);
watch([open, scope, mode, term], clear, { flush: "sync" });
function show() {
  scope.value =
    dbs.value.find((c) => c.profile.database === ws.current.profile.database)
      ?.id || "";
  mode.value = modes.value[0];
  open.value = true;
}
async function load() {
  clear();
  const key = generation,
    text = term.value.trim();
  for (const db of dbs.value.filter(
    (c) => !scope.value || scope.value === c.id,
  )) {
    if (key !== generation) return;
    const requestId = (busy.value = crypto.randomUUID());
    try {
      const data = await api<{ rows: string[][]; more: boolean }>("execute", {
        id: db.id,
        action: "directory",
        requestId,
        text,
      });
      if (key !== generation) return;
      const max = 30000 - rows.value.length;
      rows.value.push(
        ...data.rows.slice(0, max).map((fields) => ({
          db,
          fields: fields.map((s, i) =>
            [3, 7].includes(i) && !safeDraft(s) ? "******" : mask(s),
          ),
        })),
      );
      if (data.more)
        warnings.value.push(
          mask(db.profile.database) + " 返回结果已截断，请缩小搜索范围",
        );
      if (rows.value.length >= 30000) {
        warnings.value.push("已达总上限，后续库未搜索");
        break;
      }
    } catch (e) {
      if (key === generation)
        warnings.value.push(mask(db.profile.database + " · " + String(e)));
    }
  }
  if (key === generation) {
    busy.value = "";
    if (!rows.value.length && !warnings.value.length)
      warnings.value = ["没有匹配的对象"];
  }
}
async function locate(db: Connection, f: string[]) {
  if (
    !ws.resolve(db.id) ||
    hub.owner(db.id) !== hub.project ||
    f.slice(0, 2).some((s) => s.includes("*") || s.includes("."))
  )
    return message.warning("对象名或连接不可用");
  const name = db.profile.kind === "postgres" ? f[0] + "." + f[1] : f[1];
  if (!ws.catalogs[db.id]) await ws.connect(db);
  if (!ws.catalogs[db.id] || !open.value || hub.owner(db.id) !== hub.project)
    return;
  ws.rememberScope(db.id);
  open.value = false;
  await ws.preview(db, name);
}
</script>
<template>
  <button v-if="modes.length" @click="show"><Search />数据库工具</button>
  <ADrawer
    v-model:open="open"
    width="min(94vw,var(--object-drawer))"
    :title="
      [hub.title, ws.current.profile.env, ws.current.profile.name].join(' · ')
    "
    destroy-on-close
  >
    <div class="toolbox">
      <nav class="op-line">
        <button
          v-for="m in modes"
          :key="m"
          :class="{ primary: m === mode }"
          @click="mode = m"
        >
          {{ m }}
        </button>
      </nav>
      <template
        v-if="
          open &&
          chosen &&
          [
            '结构同步',
            '容量分析',
            '视图设计',
            '账号管理',
            '用户与权限',
            '数据字典与 ER 图',
            '内容搜索',
          ].includes(mode)
        "
      >
        <div class="op-line">
          数据库<select
            :value="chosen.id"
            @change="scope = ($event.target as HTMLSelectElement).value"
          >
            <option v-for="d in dbs" :key="d.id" :value="d.id">
              {{ mask(d.profile.database) }}
            </option>
          </select>
        </div>
        <DatabaseReview
          v-if="mode === '结构同步' || mode === '容量分析'"
          :key="chosen.id + mode"
          :db="chosen"
          :capacity="mode === '容量分析'"
        />
        <Administration
          v-else-if="mode === '视图设计' || mode === '账号管理'"
          :key="chosen.id + mode"
          :db="chosen"
          :view="mode === '视图设计'"
        />
        <ValueSearch v-else-if="mode === '内容搜索'" :db="chosen" /><SchemaMap
          v-else
          :db="chosen"
          :permissions="mode === '用户与权限'"
        />
      </template>
      <section v-if="mode === '对象搜索'">
        <form class="op-line" @submit.prevent="load">
          <select v-model="scope" aria-label="搜索范围">
            <option value="">全部已列出的库</option>
            <option v-for="d in dbs" :key="d.id" :value="d.id">
              {{ mask(d.profile.database) }}
            </option>
          </select>
          <AInput
            v-model:value="term"
            :maxlength="128"
            placeholder="表名、字段名或注释"
            allow-clear
          />
          <button v-if="busy" type="button" @click="stop">停止</button
          ><button v-else class="primary" type="submit">搜索</button>
        </form>
        <p v-for="w in warnings" :key="w">{{ w }}</p>
        <template v-if="rows.length"
          ><table>
            <thead>
              <tr>
                <th>数据库 / 模式</th>
                <th>对象</th>
                <th>字段</th>
                <th>类型</th>
                <th>允许空</th>
                <th>字段注释</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="{ db, fields: f } in rows.slice(
                  (page - 1) * 50,
                  page * 50,
                )"
                :key="JSON.stringify([db.id, f[0], f[1], f[4]])"
              >
                <td>
                  {{ mask(db.profile.database) }}
                  {{ db.profile.kind === "postgres" ? "/ " + f[0] : "" }}
                </td>
                <td>
                  <button
                    @click="locate(db, f)"
                    :title="f[2] === 'VIEW' ? '打开视图' : '打开表'"
                  >
                    {{ f[1] }}</button><small>{{ f[3] }}</small>
                </td>
                <td>{{ f[4] }}</td>
                <td>{{ f[5] }}</td>
                <td>{{ f[6] === "YES" ? "是" : "否" }}</td>
                <td>{{ f[7] }}</td>
              </tr>
            </tbody>
          </table>
          <APagination
            v-model:current="page"
            :total="rows.length"
            :page-size="50"
            :show-size-changer="false"
            :show-total="(n) => '共 ' + n + ' 个字段'"
        /></template>
      </section>
      <ResultCompare v-if="open && mode === '结果对比'" /></div
  ></ADrawer>
</template>
<style>
.toolbox {
  color: var(--ink);
  font-size: var(--font);
}
.toolbox .op-line,
.toolbox table {
  margin-bottom: var(--lg);
}
.toolbox select {
  max-width: var(--op-input);
  background: var(--bg);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  padding: var(--sm);
  height: var(--row);
  color: inherit;
}
.toolbox table {
  width: 100%;
  border-collapse: collapse;
  overflow-wrap: anywhere;
}
.toolbox td,
.toolbox th {
  text-align: left;
  padding: var(--gap);
  border-bottom: 1px solid var(--grid);
}
.toolbox th {
  background: var(--wash);
  white-space: nowrap;
}
.toolbox small {
  display: block;
  color: var(--secondary);
}
.toolbox td button {
  color: var(--accent);
  white-space: normal;
  height: auto;
  text-align: left;
}
.toolbox tr:hover {
  background: var(--wash);
}
</style>
