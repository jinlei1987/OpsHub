import { defineStore, getActivePinia } from "pinia";
import { ref } from "vue";
const names: Record<string, string> = {
  transfer_apply: "数据传输",
  edit_apply: "表数据变更 / 导入",
  database_backup: "数据库备份恢复",
  project_export: "项目导出",
  project_import: "项目导入",
  export_csv: "导出 CSV",
  export_xlsx: "导出 XLSX",
  ssh_batch: "批量命令",
  database_admin: "数据库管理",
  project_import_legacy: "凭据迁移",
  ssh_files: "SSH 文件操作",
  ssh_connect: "SSH 连接",
};
const actions: Record<string, string> = {
  pull: "拉取镜像",
  buildImage: "构建镜像",
  load: "导入镜像",
  save: "保存镜像",
  relayImage: "传输镜像",
  deploy: "Compose 部署",
  volumeImport: "恢复本地卷",
  volumeSend: "传输卷",
  volumeExport: "下载卷",
  volumeRestore: "恢复卷",
  volumeBackup: "备份卷",
  rebuild: "重建容器",
  create: "创建容器",
  composeUpdate: "更新服务",
  composeRollback: "回滚服务",
  registryPush: "推送镜像",
  updateImage: "更新镜像",
  batchStart: "批量启动",
  batchStop: "批量停止",
  batchRestart: "批量重启",
  upload: "上传文件",
  download: "下载文件",
};
type Activity = {
  key: string;
  label: string;
  target: string;
  start: number;
  end?: number;
  state: string;
};
export const useActivities = defineStore("activities", () => {
  const jobs = ref<Activity[]>([]);
  function start(label: string, target: string) {
    jobs.value = [
      {
        key: crypto.randomUUID(),
        label,
        target,
        start: Date.now(),
        state: "进行中",
      },
      ...jobs.value.filter((j, i) => !j.end || i < 99),
    ];
    const job = jobs.value[0];
    return (state: string) => {
      job.state = state;
      job.end = Date.now();
    };
  }
  return { jobs, start };
});
export function track(command: string, args?: Record<string, unknown>) {
  if (!getActivePinia()) return;
  const r = args?.request as { action?: string; id?: string } | undefined;
  if (
    command === "ssh_files" &&
    !["relay", "packZip", "sync", "extract", "save", "restoreVersion"].includes(
      r?.action || "",
    )
  )
    return;
  if (command === "database_backup" && r?.action === "list") return;
  const label =
    command === "docker_request"
      ? actions[String(args?.action)]
      : names[command];
  const target = args?.id ?? r?.id;
  if (label)
    return useActivities().start(
      label,
      typeof target === "string" && /^[0-9a-f-]{36}(\/|$)/.test(target)
        ? target.slice(0, 36)
        : "",
    );
}
