import { computed } from "vue";
import { names, titleOf } from "../api/client";
import { parentId } from "../api/database-scope";
import { useOps, labels } from "./ops";
import { useWorkspace } from "./workspace";

export function useProjectResources() {
  const hub = useOps(),
    ws = useWorkspace();
  const resources = computed(() => [
    ...ws.saved
      .filter((c) => hub.owner(c.id) === hub.project)
      .map((c) => ({
        id: c.id,
        name: c.profile.name,
        type: titleOf(c),
        environment: names[c.profile.env],
        host: c.profile.tunnel?.id,
        kind: "database" as const,
        remembered: c.remembered,
        busy:
          ws.busyFamily(c.id) ||
          ws.tabs.some((t) => parentId(t.id) === c.id) ||
          Object.keys(ws.catalogs).some((id) => parentId(id) === c.id),
      })),
    ...hub.assets.map((a) => ({
      id: a.id,
      name: a.name,
      type: labels[a.kind],
      environment: names[a.env],
      host: a.kind === "ssh" ? a.id : a.via,
      kind: a.kind,
      remembered: !!a.hasKey,
      busy: hub.opened.some(
        (t) => t.assetId === a.id || t.paneHosts?.includes(a.id),
      ),
    })),
  ]);
  const group = computed(() => {
    const selected = resources.value.find((r) => r.id === hub.moving);
    const routes = new Map(
      hub.assets
        .filter((a) => a.kind === "ssh")
        .map((a) => [a.id, a.ssh?.jump || a.id]),
    );
    const root = (id?: string) => id && (routes.get(id) || id);
    const host = root(selected?.host);
    return resources.value.filter(
      (r) => r === selected || (host && root(r.host) === host),
    );
  });
  return { resources, group };
}
