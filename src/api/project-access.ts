import { track } from "../stores/activities";
import { shallowRef, reactive } from "vue";
import { invoke } from "@tauri-apps/api/core";

export const unlocked = reactive(new Set<string>());
export const promptAccess = shallowRef<{
  project: string;
  setup: boolean;
  importing: boolean;
  reuseKey: boolean;
  legacyCount: number;
  recovery: boolean;
  done: (ok: boolean) => void;
}>();
const requests = new Map<string, Promise<void>>();
let queue = Promise.resolve();
// 仅在本次运行内去重，用户仍可从项目锁菜单主动重试。
const legacyChecked = new Set<string>();

export function checkUnlockedProject(project: string) {
  if (!unlocked.has(project)) return;
  return (
    requests.get(project) ??
    (legacyChecked.has(project) ? undefined : access(project))
  );
}

export type ImportRow = { id: string; label: string; status: string };
export async function importLegacy(project: string, only?: string) {
  // 这里不能进入 api 的自动解锁循环，锁定时由当前弹窗处理失败。
  const finish = track("project_import_legacy", { id: project });
  try {
    const rows = await invoke<ImportRow[] | number>(
      "project_import_legacy",
      only ? { project, only } : { project },
    );
    finish?.(
      Array.isArray(rows) && rows.some((row) => row.status !== "已导入")
        ? "有失败项"
        : "已完成",
    );
    return rows;
  } catch (error) {
    finish?.("失败 / 待核实");
    throw error;
  }
}

// 多个 SSH 窗格、Docker 和数据库并发访问时只显示一个密码框。
export function access(project: string, importing = false): Promise<void> {
  const existing = requests.get(project);
  if (existing) return existing;
  const task = queue
    .then(async () => {
      const status = await invoke<ProjectStatus>("project_status", { project });
      const ask = (reuseKey: boolean) =>
        new Promise<boolean>((done) => {
          promptAccess.value = {
            project,
            setup: !status.configured && !reuseKey,
            importing: reuseKey,
            reuseKey,
            legacyCount: status.legacyCount ?? 0,
            recovery: status.recovery,
            done,
          };
        });
      if (!status.unlocked && !(await ask(false)))
        throw Error("已取消项目解锁");
      unlocked.add(project);
      const pending =
        (status.legacyCount ?? 0) > 0 && !legacyChecked.has(project);
      legacyChecked.add(project);
      if (importing || pending) await ask(true);
    })
    .finally(() => requests.delete(project));
  queue = task.catch(() => undefined);
  requests.set(project, task);
  return task;
}
export const passwordHint =
  "至少 8 个字符。设置后请单独保存恢复密钥，忘记密码时可用它重置。";
export function checkPassword(value: string, again: string) {
  if (
    !value.trim() ||
    [...value].length < 8 ||
    new TextEncoder().encode(value).length > 1024
  )
    return "项目密码至少 8 个字符，最多 1024 字节";
  return value !== again ? "两次输入的项目密码不一致" : "";
}

export type ProjectStatus = {
  legacyCount?: number;
  configured: boolean;
  unlocked: boolean;
  recovery: boolean;
};
export type ProjectSaveResult = { id: string; recovery: string | null };
type RecoveryAction =
  | { mode: "receipt"; token: string }
  | { mode: "reset"; available: boolean }
  | { mode: "issue"; replace: boolean };

export const recoveryPrompt = shallowRef<{
  project: string;
  action: RecoveryAction;
  done: (ok: boolean) => void;
}>();

// 交付密钥后才继续原操作，密钥不进入工作区快照或持久化状态。
export function showRecovery(project: string, action: RecoveryAction) {
  return new Promise<boolean>((done) => {
    recoveryPrompt.value = { project, action, done };
  });
}
