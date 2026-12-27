<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, type Connection } from "../api/client";
import { mask } from "../api/privacy";
import { copyText } from "../api/clipboard";
import { useWorkspace } from "../stores/workspace";
import { useOps } from "../stores/ops";
import { sizeLabel } from "../stores/ssh-transfers";
import { useMonitoring } from "../stores/monitoring";
const monitoring = useMonitoring();
const props = defineProps<{ db: Connection; capacity: boolean }>();
const hub = useOps(),
  ws = useWorkspace(),
  selected = ref(""),
  busy = ref(false),
  error = ref(""),
  done = ref(false),
  order = ref("total");
const targets = computed(() =>
  ws.queryTargets.filter(
    (c) =>
      c.id !== props.db.id &&
      c.profile.kind === props.db.profile.kind &&
      hub.owner(c.id) === hub.owner(props.db.id),
  ),
);
const label = (d: Connection) =>
  mask(
    [d.profile.env, d.profile.name, d.profile.database, d.profile.schema]
      .filter(Boolean)
      .join(" / "),
  );
const history = ref<{ at: string; total: number }[]>([]);
const sizes = ref<
  { name: string; data: number; idx: number; total: number; growth: number }[]
>([]);
const ranked = computed(() =>
  sizes.value
    .slice()
    .sort(
      (a, b) =>
        b[order.value as "total" | "idx" | "growth"] -
        a[order.value as "total" | "idx" | "growth"],
    ),
);
const plan = ref<{ title: string; sql: string; checked: boolean }[]>([]);
const sql = computed(() =>
  plan.value
    .filter((r) => r.checked)
    .map((r) => r.sql)
    .join("\n"),
);
watch(selected, () => {
  plan.value = [];
  done.value = false;
  error.value = "";
});
async function load() {
  const target = targets.value.find((c) => c.id === selected.value);
  if (!props.capacity && !target) return;
  busy.value = true;
  error.value = "";
  plan.value = [];
  done.value = false;
  const read = async (id: string) => {
    const r = await api<{ rows: string[][]; more: boolean }>("execute", {
      id,
      action: props.capacity ? "capacity" : "schema_snapshot",
      text: "",
      requestId: crypto.randomUUID(),
    });
    if (r.more) throw Error("目录被截断，请缩小范围");
    return r.rows;
  };
  try {
    const source = await read(props.db.id);
    if (props.capacity) {
      const previous = new Map(sizes.value.map((x) => [x.name, x.total]));
      sizes.value = source.map(([name, a, b]) => {
        const data = Number(a),
          idx = Number(b),
          total = data + idx;
        return {
          name,
          data,
          idx,
          total,
          growth: total - (previous.get(name) ?? total),
        };
      });
      const total = sizes.value.reduce((n, r) => n + r.total, 0);
      const scope = { id: props.db.id, env: props.db.profile.env };
      const last = monitoring.series(scope, "size").at(-1)?.values[0];
      const spike = !!last && total > last * 1.2 && total - last > 10485760;
      monitoring.add(hub.owner(scope.id), {
        ...scope,
        kind: "size",
        values: [total],
        warning: spike,
        note: spike ? "数据库容量增加超过 20% 且超过 10 MiB" : undefined,
      });
      history.value = [
        ...history.value.slice(-29),
        {
          at: new Date().toLocaleTimeString(),
          total: sizes.value.reduce((sum, x) => sum + x.total, 0),
        },
      ];
    } else if (target) {
      const right = await read(target.id);
      const key = (r: string[]) => JSON.stringify(r.slice(0, 2));
      const my = props.db.profile.kind === "mysql",
        quote = my ? String.fromCharCode(96) : '"',
        q = (s: string) => quote + s.replaceAll(quote, quote + quote) + quote;
      const dest = new Map(right.map((r) => [key(r), r])),
        left = new Set(source.map(key)),
        tables = new Set(right.map((r) => r[0]));
      const prefix = my
        ? target.profile.database
        : target.profile.schema || ws.catalogs[target.id]?.schema;
      for (const r of source) {
        const [
            table,
            col,
            type,
            nullable,
            def,
            extra,
            keys,
            comment,
            collation,
          ] = r,
          old = dest.get(key(r));
        if (JSON.stringify(old) === JSON.stringify(r)) continue;
        const qualified = (prefix ? q(prefix) + "." : "") + q(table);
        const simple =
          /^(?:(?:smallint|int|integer|bigint|text|boolean|date|timestamp|timestamp without time zone|double precision|real)|(?:varchar|character varying|char|character|numeric|decimal)\(\d+(?:,\s*\d+)?\))$/i.test(
            type,
          );
        let statement = "";
        if (
          tables.has(table) &&
          simple &&
          !extra &&
          !keys &&
          !comment &&
          def === "0" &&
          (!collation || (my && /^\w+$/.test(collation)))
        ) {
          const ddl = "ALTER TABLE " + qualified;
          const column =
            q(col) +
            " " +
            type +
            (collation ? " COLLATE " + collation : "") +
            (nullable === "NO" ? " NOT NULL" : " NULL");
          if (!old) statement = ddl + " ADD COLUMN " + column + ";";
          else if (
            !old[5] &&
            !old[6] &&
            !old[7] &&
            old[4] === "0" &&
            old[8] === collation
          ) {
            if (my) statement = ddl + " MODIFY COLUMN " + column + ";";
            else
              statement = [
                type !== old[2]
                  ? ddl + " ALTER COLUMN " + q(col) + " TYPE " + type + ";"
                  : "",
                nullable !== old[3]
                  ? ddl +
                    " ALTER COLUMN " +
                    q(col) +
                    (nullable === "NO" ? " SET" : " DROP") +
                    " NOT NULL;"
                  : "",
              ]
                .filter(Boolean)
                .join("\n");
          }
        }
        plan.value.push({
          title: mask(
            table +
              "." +
              col +
              " · " +
              (old
                ? old[2] + (old[3] === "NO" ? " 非空" : " 可空")
                : tables.has(table)
                  ? "缺字段"
                  : "缺表") +
              " → " +
              type +
              (nullable === "NO" ? " 非空" : " 可空"),
          ),
          sql: statement,
          checked: false,
        });
      }
      for (const r of right)
        if (!left.has(key(r)))
          plan.value.push({
            title: mask(r[0] + "." + r[1] + " · 仅目标存在，保留"),
            sql: "",
            checked: false,
          });
    }
    done.value = true;
  } catch (e) {
    error.value = mask(String(e));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="review">
    <div class="op-line">
      <strong>{{ label(db) }}</strong>
      <select v-if="capacity" v-model="order">
        <option value="total">总量排行</option>
        <option value="idx">索引排行</option>
        <option value="growth">增长排行</option>
      </select>
      <select v-else :disabled="busy" v-model="selected">
        <option value="">选择同项目同类型目标库</option>
        <option v-for="c in targets" :key="c.id" :value="c.id">
          {{ label(c) }}
        </option>
      </select>
      <button
        class="primary"
        :disabled="busy || (!capacity && !selected)"
        @click="load"
      >
        {{ busy ? "读取中…" : capacity ? "采样" : "比较字段" }}
      </button>
    </div>
    <p v-if="error" role="alert">{{ error }}</p>
    <template v-if="capacity">
      <strong
        class="failure"
        v-if="
          monitoring.series({ id: db.id, env: db.profile.env }, 'size').at(-1)
            ?.warning
        "
        >本次数据库容量增长超过 20% 且超过 10 MiB</strong
      >
      <p>按当前库或模式的可见表估算，增长量相对上次采样。关闭面板清空趋势。</p>
      <div v-if="history.length">
        合计 {{ sizeLabel(history.at(-1)!.total) }}
        <meter
          v-for="(v, i) in history"
          :key="i"
          :value="v.total"
          :max="Math.max(1, ...history.map((x) => x.total))"
          :title="v.at + ' · ' + sizeLabel(v.total)"
        />
      </div>
      <table>
        <thead>
          <tr>
            <th>表</th>
            <th>数据</th>
            <th>索引</th>
            <th>总量</th>
            <th>增长</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in ranked" :key="r.name">
            <td>{{ mask(r.name) }}</td>
            <td>{{ sizeLabel(r.data) }}</td>
            <td>{{ sizeLabel(r.idx) }}</td>
            <td>{{ sizeLabel(r.total) }}</td>
            <td>
              {{ r.growth < 0 ? "−" : "" }}{{ sizeLabel(Math.abs(r.growth)) }}
            </td>
          </tr>
        </tbody>
      </table>
    </template>
    <template v-else
      ><p>
        以左侧库为准，仅为已有表的普通列生成
        SQL。缺表、索引、默认表达式和特殊定义需手工核对，不比较默认值内容。类型收窄及非空可能失败或丢失数据，执行前请备份。
      </p>
      <label v-for="(row, i) in plan" :key="i"
        ><input type="checkbox" v-model="row.checked" :disabled="!row.sql" />{{
          row.title
        }}
        {{ row.sql ? "" : " · 手工核对" }}</label
      >
      <p v-if="done && !plan.length">未发现可见字段差异</p>
      <pre v-if="sql">{{ mask(sql) }}</pre>
      <button :disabled="!sql || mask(sql) !== sql" @click="copyText(sql)">
        复制所选 SQL，不执行
      </button></template
    >
  </div>
</template>
<style scoped>
.review {
  overflow: auto;
  min-height: 0;
}
.review label {
  display: block;
  padding: var(--gap);
}
table {
  width: 100%;
  text-align: right;
}
tr > :first-child {
  text-align: left;
}
td,
th {
  padding: var(--gap);
  border-bottom: 1px solid var(--line);
}
meter {
  width: var(--lg);
}
</style>
