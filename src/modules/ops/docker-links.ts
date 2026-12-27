import type { Asset } from "../../stores/ops";
import type { Kind, Connection } from "../../api/client";
import type { Details } from "./docker-details.vue";
type Port = Details["ports"][number];
export const defaults: Record<string, Kind> = {
  "3306": "mysql",
  "5432": "postgres",
  "6379": "redis",
  "27017": "mongo",
};
export function published(port: Port) {
  return (
    port.mode === "published" &&
    /^\d+\/tcp$/.test(port.target) &&
    Number(port.port) > 0 &&
    ["", "0.0.0.0", "127.0.0.1"].includes(port.host || "")
  );
}
export function matchesDatabase(
  a: Asset,
  port: Port,
  c: Connection,
  owner: string,
) {
  const p = c.profile;
  return (
    published(port) &&
    owner === a.project &&
    (!defaults[port.target.split("/")[0]] ||
      defaults[port.target.split("/")[0]] === p.kind) &&
    p.env === a.env &&
    !p.bastion &&
    ["localhost", "127.0.0.1"].includes(p.host) &&
    Number(port.port) === p.port &&
    (a.via ? p.tunnel?.id === a.via && !a.bastion : !p.tunnel && !a.bastion)
  );
}
