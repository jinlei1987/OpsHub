import { unlocked } from "../api/project-access";
import { computed, ref, watch } from "vue";
import { message } from "ant-design-vue";
import { api, desktop } from "../api/client";
import { safeDraft } from "../api/privacy";
import { useWorkspace } from "./workspace";
import { useOps } from "./ops";

export { safeDraft } from "../api/privacy";
export function useWorkspaceSnapshot() {
  const ws = useWorkspace(),
    hub = useOps();
  const remember = ref(
    desktop && localStorage.getItem("remember-workspace") !== "off",
  );
  const identity = (id: string) => {
    const c = ws.resolve(id);
    if (c) return JSON.stringify([hub.owner(id), c.profile]);
  };
  const host = (id: string) => {
    const a = hub.state.assets.find((v) => v.id === id && v.kind === "ssh");
    return (
      a &&
      JSON.stringify([
        a.project,
        a.env,
        a.id,
        a.host,
        a.port,
        a.user,
        a.bastion,
      ])
    );
  };
  function capture(project: string) {
    return {
      keepHistory: ws.keepHistory.has(project),
      presets: ws.presets.filter(
        (p) => hub.owner(p.id) === project && identity(p.id) === p.target,
      ),
      favorites: ws.favorites
        .filter(
          (f) =>
            hub.owner(f.id) === project &&
            [f.name, f.text, f.folder].every(safeDraft),
        )
        .map((f) => ({ ...f, target: identity(f.id) })),
      queries: ws.tabs
        .filter(
          (t) =>
            t.view === "query" &&
            hub.owner(t.id) === project &&
            safeDraft(t.text),
        )
        .map((t) => ({
          id: t.id,
          target: identity(t.id),
          name: t.name,
          text: t.text,
          dirty: t.initial !== t.text,
          active: t.key === ws.active,
        })),
      terminals: hub.tabs
        .filter((t) => t.asset.kind === "ssh" && t.asset.project === project)
        .map((t) => ({
          ids: (t.paneHosts || [t.assetId]).map(host),
          layout: t.layout,
          focus: t.focusId,
          dirs: t.dirs,
          active: t.key === hub.page,
        })),
    };
  }
  let pending = Promise.resolve();
  function save(project: string, content: string) {
    pending = pending
      .then(async () => {
        if (unlocked.has(project))
          await api("workspace_snapshot", { project, content });
      })
      .catch((e) => {
        message.warning("工作区未保存 · " + String(e));
      });
  }
  const started = new Set<string>();
  async function attach(project: string, initial = false) {
    if (started.has(project)) return;
    started.add(project);
    let timer: number | undefined;
    // 查询输入只追踪草稿变化，历史在记录或归属变化后才重新筛选。
    const logs = computed(() =>
      ws.keepHistory.has(project)
        ? ws.history
            .filter(
              (h) =>
                h.project === project &&
                hub.owner(h.id) === project &&
                safeDraft(h.text),
            )
            .map((h) => ({ ...h, target: identity(h.id) }))
        : [],
    );
    const snapshot = () => {
      const state = { ...capture(project), logs: logs.value.slice() };
      // 给草稿、布局与收藏留出空间，优先舍弃最早的历史。
      const encoder = new TextEncoder();
      const bytes = (v: unknown) => encoder.encode(JSON.stringify(v)).length;
      let remaining = 1_990_000 - bytes({ ...state, logs: [] });
      const end = state.logs.findIndex((h) => (remaining -= bytes(h) + 1) < 0);
      if (end >= 0) state.logs.length = end;
      return JSON.stringify(state);
    };
    const original = snapshot();
    if (remember.value)
      try {
        const raw = await api<string | null>("workspace_snapshot", {
          project,
          content: null,
        });
        if (raw && unlocked.has(project) && original === snapshot()) {
          const data = JSON.parse(raw) as ReturnType<typeof capture> & {
            logs?: typeof logs.value;
          };
          const owned = (r: { id: string; target?: string }) =>
            !!r.target &&
            hub.owner(r.id) === project &&
            identity(r.id) === r.target;
          if (data.keepHistory) {
            ws.keepHistory.add(project);
            ws.mergeHistory([
              ...ws.history,
              ...(data.logs || [])
                .filter((h) => owned(h) && safeDraft(h.text))
                .map(({ target, ...h }) => h),
            ]);
          }
          for (const p of data.presets || [])
            if (
              owned(p) &&
              !ws.presets.some(
                (x) =>
                  x.target === p.target &&
                  x.id === p.id &&
                  x.object === p.object &&
                  x.name === p.name,
              )
            )
              ws.presets.push(p);
          for (const f of data.favorites || []) {
            if (
              owned(f) &&
              [f.name, f.folder, f.text].every(safeDraft) &&
              !ws.favorites.some(
                (v) =>
                  v.id === f.id && v.name === f.name && v.folder === f.folder,
              )
            )
              ws.favorites.push({
                id: f.id,
                name: f.name,
                folder: f.folder,
                text: f.text,
              });
          }
          // 锁定只关闭真实连接，重新解锁时避免重复打开保留的示例库标签。
          const keepDemo = !initial && ws.tabs.some((t) => t.id === "demo");
          const rows = data.queries.filter(
            (t) =>
              !(keepDemo && t.id === "demo") &&
              hub.owner(t.id) === project &&
              t.target &&
              identity(t.id) === t.target,
          );
          if (rows.length || data.terminals.length) {
            if (initial && rows.length)
              ws.tabs = ws.tabs.filter((t) => hub.owner(t.id) !== project);
            let key = "";
            for (const t of rows) {
              ws.create(t.id, t.name, t.text);
              if (ws.tab && t.dirty) ws.tab.initial = null;
              if (t.active) key = ws.active;
            }
            if (key) ws.activateTab(key);
            let selected = "";
            for (const t of data.terminals) {
              const hosts = t.ids.map((key) =>
                hub.state.assets.find((a) => key && host(a.id) === key),
              );
              const a = hosts[0];
              if (
                !a ||
                a.project !== project ||
                hosts.some((v) => v?.project !== a.project)
              )
                continue;
              const key = crypto.randomUUID();
              hub.opened.push({
                key,
                assetId: a.id,
                ordinal:
                  1 + hub.opened.filter((v) => v.assetId === a.id).length,
                autoConnect: false,
                paneHosts: hosts.map((v) => v!.id),
                focusId: t.focus,
                layout: t.layout,
                dirs: t.dirs,
              });
              if (t.active) selected = key;
            }
            if (selected) hub.activate(selected);
          }
        }
      } catch (e) {
        started.delete(project);
        message.warning("当前项目未恢复，已暂停自动保存 · " + String(e));
        return;
      }
    if (!unlocked.has(project)) {
      started.delete(project);
      return;
    }
    const stop = watch(
      [
        remember,
        () => (remember.value ? JSON.stringify(capture(project)) : ""),
        () => (remember.value ? logs.value : null),
      ],
      ([enabled]) => {
        localStorage.setItem("remember-workspace", enabled ? "on" : "off");
        window.clearTimeout(timer);
        if (enabled)
          timer = window.setTimeout(() => save(project, snapshot()), 400);
        else save(project, "");
      },
    );
    // 锁定或归档时停止旧项目的定时写入，恢复并再次解锁后重新挂载。
    const unwatch = watch(
      () => unlocked.has(project),
      (active) => {
        if (active) return;
        window.clearTimeout(timer);
        stop();
        ws.presets = ws.presets.filter((p) => hub.owner(p.id) !== project);
        ws.favorites = ws.favorites.filter((f) => hub.owner(f.id) !== project);
        ws.history = ws.history.filter((h) => h.project !== project);
        ws.keepHistory.delete(project);
        started.delete(project);
        unwatch();
      },
    );
  }
  async function start() {
    if (!desktop) return;
    await attach(hub.project, true);
    watch(
      () => Array.from(unlocked),
      (projects) => {
        for (const p of projects) void attach(p);
      },
      { immediate: true },
    );
  }
  return { remember, start };
}
