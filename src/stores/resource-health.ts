import { computed, ref, watch, onScopeDispose } from "vue";
import { message } from "ant-design-vue";
import { api } from "../api/client";
import { access, unlocked } from "../api/project-access";
import { useOps } from "./ops";
import { useWorkspace } from "./workspace";

export function useResourceHealth() {
  const hub = useOps(),
    ws = useWorkspace();
  const targets = computed(() => [
    ...ws.saved
      .filter((c) => hub.owner(c.id) === hub.project)
      .map((c) => ({
        id: c.id,
        env: c.profile.env,
        kind: "database",
        profile: c.profile,
      })),
    ...hub.assets.map((a) => ({
      id: a.id,
      env: a.env,
      kind: a.kind,
      profile: a,
    })),
  ]);
  const results = ref<
    Record<string, { label: string; hint?: string; ok?: boolean }>
  >({});
  const busy = ref(false),
    progress = ref("");
  let generation = 0;
  function cancel() {
    generation++;
    busy.value = false;
    results.value = {};
    progress.value = "";
  }
  watch([() => hub.project, targets], cancel, { deep: true, flush: "sync" });
  watch(
    () => unlocked.has(hub.project),
    (ready) => {
      if (!ready) cancel();
    },
    { flush: "sync" },
  );
  onScopeDispose(cancel);
  async function check(ids: string[]) {
    if (busy.value) return;
    const queue = targets.value.filter((t) => ids.includes(t.id));
    const count = queue.length;
    if (!count) return;
    const project = hub.project,
      current = ++generation;
    busy.value = true;
    progress.value = "等待解锁";
    let done = 0,
      failed = 0;
    try {
      await access(project);
      if (current !== generation) return;
      for (const t of queue) results.value[t.id] = { label: "排队中" };
      progress.value = "检测中 0 / " + count;
      async function worker() {
        while (queue.length && current === generation) {
          const { id, kind, env } = queue.shift()!;
          results.value[id] = { label: "检测中" };
          try {
            const ms = await api<number>("resource_health", {
              project,
              id,
              kind,
              env,
            });
            if (current !== generation) return;
            results.value[id] = {
              ok: true,
              label: "正常 · " + ms + " ms",
              hint: new Date().toLocaleTimeString() + " 检测通过，点击重新检测",
            };
          } catch (e) {
            if (current !== generation) return;
            failed++;
            const reason = String(e);
            results.value[id] = {
              ok: false,
              label: "异常",
              hint:
                new Date().toLocaleTimeString() +
                " · " +
                (/^[\u4e00-\u9fff，]{1,36}$/.test(reason)
                  ? reason
                  : "连接检测失败"),
            };
          }
          progress.value = "检测中 " + ++done + " / " + count;
        }
      }
      await Promise.all([worker(), worker()]);
      if (current === generation)
        progress.value = "本次正常 " + (done - failed) + " · 异常 " + failed;
    } catch {
      if (current === generation) {
        progress.value = "";
        message.info("未解锁项目，已取消检测");
      }
    } finally {
      if (current === generation) busy.value = false;
    }
  }
  return { check, results, busy, progress };
}
