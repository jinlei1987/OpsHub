import { defineStore } from "pinia";
import { watch, ref, onScopeDispose } from "vue";
import { notification } from "ant-design-vue";
import { useOps } from "./ops";
import { DAY, useMonitoring } from "./monitoring";
import { backgroundRead } from "../api/client";
import { unlocked } from "../api/project-access";
import { mask } from "../api/privacy";

type Site = { id: string; env: string; address: string; label: string };
export const useSites = defineStore("sites", () => {
  const hub = useOps(),
    monitor = useMonitoring(),
    sites = ref<Site[]>([]),
    busy = ref(false);
  let timer: number | undefined,
    epoch = 0;
  function stop() {
    clearTimeout(timer);
    epoch++;
    busy.value = false;
    for (const s of sites.value) notification.close(s.id);
    sites.value = [];
  }
  onScopeDispose(stop);
  watch([() => hub.project, () => unlocked.has(hub.project)], stop, {
    flush: "sync",
  });
  async function enable(address: string, env: string) {
    const project = hub.project,
      gen = epoch;
    const url = new URL(address);
    if (
      !["http:", "https:"].includes(url.protocol) ||
      url.search ||
      url.hash ||
      url.username ||
      url.password ||
      url.href.length > 1024
    )
      throw Error("请使用无账号、参数和片段的 HTTP(S) 地址");
    const hash = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(env + " " + url.href),
    );
    const id =
      "site-" +
      Array.from(new Uint8Array(hash), (n) =>
        n.toString(16).padStart(2, "0"),
      ).join("");
    if (gen !== epoch || !unlocked.has(project)) return;
    if (sites.value.length >= 10 || sites.value.some((s) => s.id === id))
      throw Error("地址已启用或已达 10 个上限");
    sites.value.push({ id, env, address: url.href, label: mask(url.host) });
    void poll();
  }
  function remove(id: string) {
    sites.value = sites.value.filter((s) => s.id !== id);
    notification.close(id);
    if (!sites.value.length) stop();
  }
  async function poll() {
    if (busy.value || !sites.value.length || !unlocked.has(hub.project)) return;
    clearTimeout(timer);
    const gen = epoch,
      project = hub.project;
    busy.value = true;
    try {
      for (const s of [...sites.value]) {
        if (gen !== epoch) return;
        if (!sites.value.includes(s)) continue;
        const report = await backgroundRead<{
          code: number;
          ms: number;
          expiry?: number;
        }>("site_probe", { project, env: s.env, address: s.address }).catch(
          () => null,
        );
        if (gen !== epoch) return;
        if (!sites.value.includes(s)) continue;
        const { code, ms, expiry } = report ?? {
          code: 0,
          ms: null,
          expiry: undefined,
        };
        const last = monitor.series(s, "site").at(-1);
        const issue = !code
          ? "连接、证书校验或超时异常"
          : code >= 400
            ? "HTTP " + code
            : expiry && expiry - Date.now() <= 30 * DAY
              ? "证书将在 30 天内到期"
              : ms != null && ms >= 2000
                ? "响应超过 2 秒"
                : "";
        const changed = issue !== (last?.tag || "");
        const note = changed
          ? s.label + " · " + (issue || "已恢复")
          : undefined;
        monitor.add(project, {
          id: s.id,
          env: s.env,
          kind: "site",
          values: [code, ms, expiry ?? null],
          tag: issue,
          note,
          warning: !!issue,
        });
        if (note)
          notification[issue ? "warning" : "success"]({
            key: s.id,
            message: note,
          });
      }
    } finally {
      if (gen === epoch) {
        busy.value = false;
        timer = window.setTimeout(poll, 60000);
      }
    }
  }
  return { sites, busy, enable, poll, remove, stop };
});
