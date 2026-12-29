//! 所有变更在 WebView 预览后，仍须在原生窗口确认不可变目标。审计不含命令、凭据或文件内容。
use super::repository::releases::Journal;
use super::{
    docker,
    engine::{self, Engine, Pool},
    managed::{self, Links},
    ssh, uuid, Asset, Result, Sessions,
};
use crate::{audit, service::Service};
use portable_pty::CommandBuilder;
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{ipc::Channel, State};
mod create;
mod deployment;
mod insights;
mod observe;
mod registry;
mod resources;
mod rollout;
mod storage;
mod volume;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    project: String,
    service: String,
    directory: String,
    #[serde(rename = "envFiles")]
    env_files: String,
    name: String,
    image: String,
    path: String,
    text: String,
    revision: String,
    ports: String,
    env: String,
    mounts: String,
    restart: String,
    ids: Vec<String>,
    services: Vec<String>,
    since: String,
    until: String,
    replicas: u32,
    page: u32,
    authenticated: bool,
    account: String,
    credential: String,
    tag: String,
}
struct Lifecycle(String);
static ACTIVE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);
impl Lifecycle {
    fn enter(engine: &str) -> Result<Self> {
        if !ACTIVE
            .lock()
            .map_err(|_| "无法确认引擎状态")?
            .insert(engine.to_owned())
        {
            return Err("当前引擎正在变更容器状态，请完成后刷新重试".into());
        }
        Ok(Self(engine.to_owned()))
    }
}
impl Drop for Lifecycle {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.remove(&self.0);
        }
    }
}
struct Target {
    asset: Asset,
    via: Option<Asset>,
    label: String,
}
impl Target {
    fn load(service: &Service, id: &str) -> Result<Self> {
        let asset = service.db.asset(id, "docker")?;
        let via = service.db.docker_host(&asset)?;
        let host = via
            .as_ref()
            .map(|a| {
                a.bastion
                    .as_ref()
                    .map(|b| b.description())
                    .unwrap_or_else(|| format!("{}@{}:{}", a.user, a.host, a.port))
            })
            .unwrap_or_else(|| "本机".into());
        let label = format!(
            "{} · {} · {}\n{}",
            service.db.project_name(&asset.project)?,
            asset.env,
            asset.name,
            host
        );
        Ok(Self { asset, via, label })
    }
    fn check(&self, service: &Service) -> Result<()> {
        let latest = Self::load(service, &self.asset.id)?;
        if self.asset.public() != latest.asset.public()
            || self.via.as_ref().map(Asset::public) != latest.via.as_ref().map(Asset::public)
            || self.via.as_ref().map(|a| &a.key_ref) != latest.via.as_ref().map(|a| &a.key_ref)
        {
            return Err("目标配置已变化，请重新打开".into());
        }
        Ok(())
    }
    async fn confirm(&self, verb: &str, what: &str) -> bool {
        let sure = rfd::AsyncMessageDialog::new()
            .set_title("再次确认 Docker 操作")
            .set_description(format!(
                "{}\n\n{} · {}\n\n操作可能影响服务或数据，请核对目标。",
                self.label, verb, what
            ))
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                verb.into(),
                "取消".into(),
            ))
            .show()
            .await;
        matches!(sure,rfd::MessageDialogResult::Custom(ref text) if text==verb)
            || matches!(sure, rfd::MessageDialogResult::Ok)
    }
}
fn check_id(id: &str) -> Result<()> {
    docker::operation("details", id).map(|_| ())
}
fn verb(action: &str, id: &str, o: &Options) -> Result<Option<&'static str>> {
    if !id.is_empty() {
        check_id(id)?;
    }
    if o.ids.len() > 32
        || o.ids
            .iter()
            .any(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("无效的批量目标".into());
    }
    let compose_source = matches!(
        action,
        "composeScale"
            | "composeScalePreview"
            | "composeCompare"
            | "composeUpdatePreview"
            | "composeRollbackPreview"
            | "composeUpdate"
            | "composeRollback"
    );
    if compose_source {
        rollout::compose::source_files(&o.path)?;
        rollout::compose::environment_files(&o.env_files)?;
    } else if !o.env_files.is_empty() {
        return Err("此操作不使用 Compose 环境文件".into());
    }
    if [&o.name, &o.image, &o.project, &o.service, &o.directory]
        .iter()
        .any(|s| s.len() > 1024 || s.chars().any(char::is_control))
        || (!compose_source && (o.path.len() > 1024 || o.path.chars().any(char::is_control)))
        || o.text.len() > 524288
    {
        return Err("参数包含控制字符或过长".into());
    }
    if matches!(
        action,
        "batchStart"
            | "batchStop"
            | "batchRestart"
            | "batchLogs"
            | "composeStop"
            | "composeRestart"
    ) {
        if o.ids.is_empty() || o.ids.len() > 32 {
            return Err("请选择 1 至 32 个容器".into());
        }
        for (i, c) in o.ids.iter().enumerate() {
            check_id(c)?;
            if o.ids[..i].contains(c) {
                return Err("容器重复".into());
            }
        }
    } else if matches!(
        action,
        "files"
            | "read"
            | "write"
            | "upload"
            | "download"
            | "rebuild"
            | "clonePreview"
            | "cloneApply"
            | "configRead"
            | "configPreview"
            | "configApply"
            | "checkImage"
            | "diagnose"
            | "composeTarget"
            | "composeScale"
            | "composeScalePreview"
            | "composeCompare"
            | "composeUpdatePreview"
            | "composeRollbackPreview"
            | "composeUpdate"
            | "composeRollback"
            | "updatePreview"
            | "rollbackPreview"
            | "updateImage"
            | "rollback"
    ) {
        check_id(id)?
    }
    Ok(Some(match action {
        "buildImage" => {
            build_args(o)?;
            "构建可信目录中的 Dockerfile，可能下载依赖、执行构建脚本或覆盖镜像标签"
        }
        "compareConfig" => {
            check_id(id)?;
            return Ok(None);
        }
        "usageSnapshot" => return Ok(None),
        "volumeExport" | "volumeSend" | "volumeImport" => {
            if action != "volumeImport" {
                resources::name(&o.name)?;
            }
            if action == "volumeSend" {
                uuid(&o.service)?;
            }
            match action {
                "volumeExport" => "下载离线卷到本机明文 TAR 文件，请妥善保管",
                "volumeSend" => "传输离线卷并在目标引擎创建新卷",
                _ => "将可信 TAR 恢复到新卷",
            }
        }
        "relayImage" | "layers" => {
            insights::digest(&o.revision)?;
            if action == "layers" {
                return Ok(None);
            }
            resources::image(&o.image)?;
            uuid(&o.service)?;
            "跨主机传输镜像"
        }
        "processes" | "launchTemplate" | "fileChanges" | "healthHistory" => {
            check_id(id)?;
            return Ok(None);
        }
        "rename" | "pause" | "unpause" => {
            check_id(id)?;
            resources::name(&o.name)?;
            match action {
                "rename" => {
                    resources::name(&o.service)?;
                    if o.service == o.name {
                        return Err("请输入不同的名称".into());
                    }
                    "重命名独立容器"
                }
                "pause" => "暂停容器，冻结全部进程",
                _ => "恢复容器运行",
            }
        }
        "volumeBackup" | "volumeRestore" => {
            resources::name(&o.name)?;
            if !id.is_empty() || !o.ids.is_empty() {
                return Err("请仅选择一个源卷".into());
            }
            if action == "volumeRestore" {
                "将备份恢复到同一引擎的新卷，不覆盖现有卷"
            } else {
                "只读复制源卷，在同一引擎创建备份卷"
            }
        }
        "diskSummary" | "diskImages" | "images" | "networks" | "network" | "volumes" | "volume"
        | "files" | "read" | "batchLogs" | "composeOpen" | "projects" | "updatePreview"
        | "rollbackPreview" => return Ok(None),
        "clonePreview" => {
            resources::name(&o.service)?;
            return Ok(None);
        }
        "cloneApply" => {
            resources::name(&o.service)?;
            "克隆独立容器，沿用环境变量，副本暂不启动"
        }
        "networkPlan" | "networkApply" => {
            rollout::network::validate(o, id)?;
            if action == "networkPlan" {
                return Ok(None);
            }
            "修改容器网络，可能中断通信"
        }
        "configApply" => "按预览配置重建，短暂停服，保留旧容器，不回滚卷数据",
        "configRead" | "configPreview" | "checkImage" | "eventWindow" => return Ok(None),
        "releaseHistory" | "composeTarget" | "diagnose" | "composeOverview" => return Ok(None),
        "composeScalePreview"
        | "composeCompare"
        | "composeUpdatePreview"
        | "composeRollbackPreview" => "解析可信的 Compose 配置",
        "composeScale" => "调整副本，缩容会永久移除多余容器及其可写层",
        "composeUpdate" => "替换选中的 Compose 服务容器",
        "composeRollback" => "使用上个镜像重建选中的 Compose 服务",
        "updateImage" => "切换镜像并检查健康状态",
        "rollback" => "回滚至保留的旧容器",
        "registryPush" => "推送镜像（可能覆盖远端版本）",
        "pull" => "拉取镜像",
        "pruneCache" => "清理超过 7 天的悬空构建缓存（无法撤销，不删卷）",
        "cleanImage" => "移除未使用镜像（不强制，不删卷）",
        "removeImage" => "移除镜像（非强制）",
        "load" => "导入镜像，可能更新同名标签",
        "save" => "导出镜像",
        "write" => "备份并写入文件",
        "upload" => "上传文件",
        "download" => "下载文件",
        "projectRead" => "读取项目配置",
        "projectWrite" => "备份并写入项目配置",
        "composeSave" => "备份并保存本机配置",
        "deployPlan" => "解析受信任的 Compose 配置（可读取主机文件）",
        "deploy" => "部署受信任的 Compose 配置，可能替换服务并访问主机文件",
        "composeRestart" | "batchRestart" => "重启所选容器",
        "composeStop" | "batchStop" => "停止所选容器",
        "batchStart" => "启动所选容器",
        "create" => "创建并启动",
        "rebuild" => "按新配置重建并保留旧容器",
        _ => return Ok(docker::operation(action, id)?.change),
    }))
}
#[cfg(test)]
async fn execute(e: &Engine, action: &str, id: &str, o: &Options) -> Result<Value> {
    execute_with_log(e, action, id, o, None).await
}
async fn execute_with_log(
    e: &Engine,
    action: &str,
    id: &str,
    o: &Options,
    journal: Option<&Journal<'_>>,
) -> Result<Value> {
    match action {
        "fileChanges" | "healthHistory" | "layers" => insights::view(e, action, id, o).await,
        "processes" | "launchTemplate" | "rename" | "pause" | "unpause" => {
            rollout::daily::run(e, action, id, o).await
        }
        "volumeBackup" | "volumeRestore" => volume::copy(e, action == "volumeRestore", o).await,
        "composeOverview" => observe::project(e, &o.project).await,
        "diagnose" => observe::diagnose(e, id).await,
        "composeTarget"
        | "composeScale"
        | "composeScalePreview"
        | "composeCompare"
        | "composeUpdatePreview"
        | "composeRollbackPreview"
        | "composeUpdate"
        | "composeRollback" => rollout::compose::run(e, action, id, o, journal).await,
        "networkPlan" | "networkApply" => rollout::network::run(e, action, id, o).await,
        "clonePreview" | "cloneApply" | "configRead" | "configPreview" | "configApply"
        | "checkImage" | "eventWindow" | "updatePreview" | "rollbackPreview" | "updateImage"
        | "rollback" => rollout::run(e, action, id, o, journal).await,
        "create" | "rebuild" => create::apply(e, action, id, o).await,
        "projectRead" | "projectWrite" | "files" | "read" | "write" | "upload" | "download"
        | "load" | "save" | "composeOpen" | "composeSave" => {
            storage::execute(e, action, id, o).await
        }
        "list" | "details" | "stats" | "logs" | "start" | "stop" | "restart" => {
            let mut op = docker::operation(action, id)?;
            if action == "logs" && !o.until.is_empty() {
                op.range(&o.since, &o.until)?
            } else if action == "logs" && !o.since.is_empty() {
                op.since(&o.since)?
            }
            docker::execute(e, &op).await
        }
        _ => resources::execute(e, action, o).await,
    }
}
async fn comparison(e: &Engine, container: &str) -> Result<Value> {
    // 不读取环境变量和启动参数，避免把凭据带入对比结果。
    let f = r#"{"image":{{json .Config.Image}},"ports":{{json .HostConfig.PortBindings}},"mounts":{{json .Mounts}}}"#;
    let v = e
        .run(&["container", "inspect", "--format", f, container], &[])
        .await?;
    let value: Value = serde_json::from_slice(&v.out).map_err(|_| "配置格式错误")?;
    let mut mounts = vec![];
    for m in value["mounts"].as_array().into_iter().flatten() {
        let source = if m["Type"] == "volume" {
            &m["Name"]
        } else {
            &m["Source"]
        };
        mounts.push(json!([m["Type"], source, m["Destination"], m["RW"]]));
    }
    mounts.sort_by_key(Value::to_string);
    Ok(json!({"image":value["image"],"ports":value["ports"],"mounts":mounts}))
}

fn build_args(o: &Options) -> Result<Vec<&str>> {
    if (!std::path::Path::new(&o.directory).is_absolute() && !o.directory.starts_with('/'))
        || o.directory.starts_with('-')
        || o.directory.contains("://")
        || o.text.len() > 4096
    {
        return Err("请选择可信绝对目录".into());
    }
    let mut args = vec![
        "build",
        "--progress=plain",
        "--tag",
        resources::image(&o.image)?,
    ];
    for pair in o.text.lines() {
        let (key, value) = pair.split_once('=').ok_or("构建参数应为 NAME=value")?;
        if !crate::privacy::safe_text(pair)
            || key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || value.chars().any(char::is_control)
        {
            return Err("只允许非敏感构建参数".into());
        }
        args.extend(["--build-arg", pair]);
    }
    args.push(&o.directory);
    Ok(args)
}

#[test]
fn build_and_portable_operations_are_scoped() {
    let mut opts = Options {
        directory: "/work/project".into(),
        image: "app:test".into(),
        text: "MODE=test".into(),
        name: "data".into(),
        ..Default::default()
    };
    assert!(verb("buildImage", "", &opts).unwrap().is_some());
    assert!(verb("volumeExport", "", &opts).unwrap().is_some());
    assert!(verb("volumeSend", "", &opts).is_err());
    for item in ["SECRET=oops", "KEY", "--flag=value", "=value"] {
        opts.text = item.into();
        assert!(verb("buildImage", "", &opts).is_err());
    }
}
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn docker_request(
    service: State<'_, Service>,
    links: State<'_, Links>,
    pool: State<'_, Pool>,
    id: String,
    action: String,
    container: String,
    options: Option<Options>,
    secret: Option<String>,
    webview: tauri::Webview,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Value> {
    let target = Target::load(&service, &id)?;
    let mut opts = options.unwrap_or_default();
    if action == "buildImage" && target.via.is_none() {
        let Some(path) = rfd::AsyncFileDialog::new()
            .set_title("选择可信 Dockerfile 所在目录")
            .pick_folder()
            .await
        else {
            return Ok(json!({"cancelled":true}));
        };
        if !path.path().join("Dockerfile").is_file() {
            return Err("目录中缺少 Dockerfile".into());
        }
        opts.directory = path.path().to_str().ok_or("目录名不支持")?.to_owned();
    }
    if matches!(
        action.as_str(),
        "registryTags" | "registryLogin" | "registryLogout"
    ) {
        let result = registry::access(&service, &target, &action, &opts).await;
        audit(&format!("docker_{action}"), uuid(&id)?, result.is_ok());
        return result;
    }
    let change = verb(&action, &container, &opts)?;
    let destination = if matches!(action.as_str(), "relayImage" | "volumeSend") {
        let other = Target::load(&service, &opts.service)?;
        if target.asset.project != other.asset.project
            || target.asset.env != other.asset.env
            || target.asset.via == other.asset.via
        {
            return Err("请选同一项目与环境的另一台引擎".into());
        }
        Some(other)
    } else {
        None
    };

    if let Some(label) = change {
        let mut description = if matches!(
            action.as_str(),
            "composeScale"
                | "composeScalePreview"
                | "composeCompare"
                | "composeUpdatePreview"
                | "composeRollbackPreview"
                | "composeUpdate"
                | "composeRollback"
        ) {
            let mut detail = format!(
                concat!(
                    "项目 {} · 服务 {}\n容器 {} · {}\n工作目录 {}\n",
                    "配置来源（按合并顺序）\n{}\n仅使用可信配置、目录和环境文件。"
                ),
                opts.project,
                opts.service,
                opts.name,
                container,
                opts.directory,
                rollout::compose::source_description(&opts.path, &opts.env_files)?
            );
            if action.starts_with("composeScale") {
                if !(1..=10).contains(&opts.replicas) {
                    return Err("副本数限 1 至 10".into());
                }
                detail.push_str(&format!("\n目标副本数 {}", opts.replicas));
                if action == "composeScale" {
                    detail.push_str(&format!(
                        "\n现有副本 {} 个，缩容前请确认无需保留可写层。",
                        opts.ids.len()
                    ))
                }
            }
            if !opts.image.is_empty() {
                detail.push_str(&format!("\n目标镜像 {}", opts.image));
            }
            if matches!(action.as_str(), "composeUpdate" | "composeRollback") {
                if opts.ids.len() != 2 {
                    return Err("请重新预览镜像版本".into());
                }
                detail.push_str(&format!(
                    concat!(
                        "\n当前镜像 ID {}\n目标镜像 ID {}\n",
                        "会短暂停服并替换容器，可写层无法恢复，卷内数据不会回滚。",
                        "验证失败时将尝试用切换前的镜像恢复。"
                    ),
                    opts.ids[0], opts.ids[1]
                ));
            }
            detail
        } else {
            format!(
                "{} {} {} {}\n{}",
                container,
                opts.name,
                opts.image,
                opts.path,
                opts.ids.join("\n")
            )
        };
        if matches!(action.as_str(), "cloneApply" | "rename") {
            description.push_str(&format!(
                "\n{} {}",
                if action == "rename" {
                    "新名称"
                } else {
                    "副本名称"
                },
                opts.service
            ));
        }
        if action == "networkApply" {
            description.push_str(&format!(
                "\n{} · {} · {}",
                rollout::network::validate(&opts, &container)?,
                opts.name,
                opts.project
            ));
        }
        if action == "deploy" {
            deployment::selection(&opts)?;
            description.push_str(&format!(
                "\n选中服务 {}\n不启动依赖，不清理其他服务和卷",
                opts.services.join("、")
            ));
        }
        if action == "registryPush" {
            crate::project_keys::guard(&target.asset.project)?;
            description = registry::description(&opts)?;
        }
        if matches!(action.as_str(), "removeImage" | "cleanImage") {
            let digest = opts
                .revision
                .strip_prefix("sha256:")
                .ok_or("请刷新后重新选择镜像")?;
            check_id(digest)?;
            description.push_str(&opts.revision);
        }
        if matches!(action.as_str(), "create" | "rebuild") {
            description.push_str(&create::preview(&opts)?)
        }
        if matches!(action.as_str(), "projectRead" | "projectWrite") {
            description.push_str("\n路径由 Compose 提供，仅在确认文件归属和路径可信时继续。");
        }
        if let Some(dest) = &destination {
            description = format!(
                "从以上引擎传输 {}\n{}\n至 {}\n目标会写入镜像层，失败后可能留有数据。",
                opts.image, opts.revision, dest.label
            );
        }
        if action == "volumeSend" {
            description = format!(
                "{} → {} · 新卷，不覆盖现有卷",
                opts.name,
                destination.as_ref().ok_or("目标不可用")?.label
            );
        }
        if action == "buildImage" {
            description.push_str(&format!("\n{}\n{}", opts.directory, opts.text));
        }
        if !target.confirm(label, &description).await {
            return Ok(json!({"cancelled":true}));
        }
        target.check(&service)?;
    }
    let host = target.via.as_ref();
    let journal = Journal {
        db: &service.db,
        scope: rollout::fingerprint(json!([
            target.asset.project,
            target.asset.env,
            target.asset.id,
            target.asset.via,
            host.map(|h| json!([h.host, h.port, h.user, h.bastion, h.env]))
        ])),
    };
    if action == "releaseHistory" {
        return journal.list(opts.page, &container);
    }
    let result = async {
        if matches!(action.as_str(), "composeOpen" | "composeSave") {
            return storage::compose(&action, &opts).await;
        }
        let e = pool.open(host, &links, secret.unwrap_or_default()).await?;
        target.check(&service)?;
        // IPC 可以来自多个标签，同一引擎切换期间不得再从其他标签启停容器。
        let _lifecycle = match action.as_str() {
            "composeScale" | "composeUpdate" | "composeRollback" | "projectWrite"
            | "removeImage" | "cleanImage" | "pruneCache" | "registryPush" | "cloneApply"
            | "networkApply" | "configApply" | "updateImage" | "rollback" | "start" | "stop"
            | "restart" | "batchStart" | "batchStop" | "batchRestart" | "composeStop"
            | "composeRestart" | "deploy" | "rename" | "pause" | "unpause" | "rebuild"
            | "volumeBackup" | "volumeRestore" | "volumeExport" | "volumeImport" | "buildImage" => {
                Some(Lifecycle::enter(host.map_or("local", |h| h.id.as_str()))?)
            }
            _ => None,
        };
        if action == "registryPush" {
            return registry::push(&e, &target, &opts).await;
        }
        if let Some(dest) = &destination {
            let _source = Lifecycle::enter(host.map_or("local", |a| &a.id))?;
            let _dest = Lifecycle::enter(dest.via.as_ref().map_or("local", |a| &a.id))?;
            dest.check(&service)?;
            let remote = pool.open(dest.via.as_ref(), &links, String::new()).await?;
            target.check(&service)?;
            dest.check(&service)?;
            if action == "volumeSend" {
                let r = volume::portable(&e, Some(&remote), &action, &opts).await;
                audit("docker_volume_receive", uuid(&dest.asset.id)?, r.is_ok());
                return r;
            }
            let transfer = insights::relay(&e, &remote, &opts).await;
            audit(
                "docker_receive_image",
                uuid(&dest.asset.id)?,
                transfer.is_ok(),
            );
            return transfer;
        }
        if matches!(action.as_str(), "volumeImport" | "volumeExport") {
            return volume::portable(&e, None, &action, &opts).await;
        }
        if action == "compareConfig" {
            return comparison(&e, &container).await;
        }
        if action == "usageSnapshot" {
            let out = e
                .run(
                    &[
                        "stats",
                        "--no-stream",
                        "--no-trunc",
                        "--format",
                        "{{.ID}} {{.CPUPerc}} {{.MemPerc}} {{.MemUsage}}",
                    ],
                    &[],
                )
                .await?;
            let text = String::from_utf8_lossy(&out.out);
            let rows: Vec<_> = text
                .lines()
                .take(256)
                .map(|line| line.split_whitespace().collect::<Vec<_>>())
                .collect();
            return Ok(json!(rows));
        }
        if action == "buildImage" {
            let progress = progress.map(|id| id.channel_on(webview));
            let args = build_args(&opts)?;
            let mut out = vec![];
            e.pipe_logged(&args, &[][..], &mut out, 2_000_000, 1800, progress.as_ref())
                .await
                .map_err(|_| "构建未确认，请核对构建日志和镜像列表")?;
            if let Some(ch) = progress {
                let _ = ch.send(out);
            }
            return Ok(json!({}));
        }
        let r = execute_with_log(&e, &action, &container, &opts, Some(&journal)).await;
        // 只在明确掉线后重新采集一次，不自动重放写入、文件选择或批量请求。
        if r.is_err()
            && e.closed()
            && change.is_none()
            && action != "composeOpen"
            && host
                .and_then(|a| a.ssh.as_ref())
                .is_some_and(|s| s.reconnect)
        {
            target.check(&service)?;
            let next = pool.open(host, &links, String::new()).await?;
            return execute_with_log(&next, &action, &container, &opts, Some(&journal)).await;
        }
        r
    }
    .await;
    if change.is_some() {
        audit(
            &format!("docker_{action}_{}", &container[..container.len().min(12)]),
            uuid(&id)?,
            result
                .as_ref()
                .is_ok_and(|v| v["cancelled"] != true && v["failed"] != true),
        );
    }
    result
}
fn terminal_args<'a>(
    container: &'a str,
    shell: &'a str,
    user: &'a str,
    dir: &'a str,
) -> Result<Vec<&'a str>> {
    check_id(container)?;
    if !matches!(shell, "/bin/bash" | "/bin/sh" | "/bin/ash" | "/bin/zsh") {
        return Err("请选择支持的 Shell".into());
    }
    let mut args = vec!["exec", "-it"];
    if !user.is_empty() {
        if user.len() > 128
            || user.matches(':').count() > 1
            || user.split(':').any(|v| {
                v.is_empty()
                    || v.starts_with('-')
                    || !v
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        {
            return Err("请填写有效用户或 UID".into());
        }
        args.extend(["--user", user])
    }
    if !dir.is_empty() {
        if dir.len() > 1024
            || !dir.starts_with('/')
            || dir.chars().any(char::is_control)
            || dir.split('/').any(|s| s == "..")
        {
            return Err("工作目录需要绝对路径".into());
        }
        args.extend(["--workdir", dir])
    }
    args.extend([container, shell]);
    Ok(args)
}
#[test]
fn terminal_options_are_separate_arguments() {
    let id = "a".repeat(64);
    assert_eq!(
        terminal_args(&id, "/bin/ash", "1000:20", "/work dir").unwrap()[5],
        "/work dir"
    );
    for (u, d) in [
        ("--privileged", "/"),
        ("", "/app/../etc"),
        ("a;b", "/"),
        ("", "relative"),
    ] {
        assert!(terminal_args(&id, "/bin/sh", u, d).is_err())
    }
}
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn docker_terminal(
    service: State<'_, Service>,
    links: State<'_, Links>,
    pool: State<'_, Pool>,
    sessions: State<'_, Sessions>,
    id: String,
    container: String,
    shell: String,
    user: Option<String>,
    workdir: Option<String>,
    session: String,
    size: [u32; 2],
    output: Channel<Vec<u8>>,
    events: Channel<managed::Event>,
) -> Result<()> {
    let target = Target::load(&service, &id)?;
    check_id(&container)?;
    uuid(&session)?;
    let user = user.unwrap_or_default();
    let workdir = workdir.unwrap_or_default();
    let args = terminal_args(&container, &shell, &user, &workdir)?;
    if !target
        .confirm(
            "进入交互终端",
            &format!("{container} · {shell}\n用户（空为默认）{user} · 目录（空为默认）{workdir}\n后续命令以容器用户权限直接执行，不再逐条确认。"),
        )
        .await
    {
        return Err("已取消".into());
    }
    target.check(&service)?;

    let key = uuid(&id)?;
    let r = async {
        let engine = pool
            .open(target.via.as_ref(), &links, String::new())
            .await?;
        let mut cmd = match engine {
            Engine::Managed(c) => {
                return managed::terminal(
                    links.inner().clone(),
                    target.asset,
                    c,
                    session,
                    size,
                    events,
                    Some(engine::remote(&args)),
                )
                .await
            }
            Engine::Local => {
                let mut c = CommandBuilder::new(engine::program());
                for k in [
                    "DOCKER_HOST",
                    "DOCKER_CONTEXT",
                    "DOCKER_TLS_VERIFY",
                    "DOCKER_CERT_PATH",
                ] {
                    c.env_remove(k);
                }
                c.arg(engine::LOCAL);
                c.args(args);
                c
            }
            Engine::Legacy(a) => {
                let mut c = CommandBuilder::new(ssh::program());
                let mut opts = ssh::args(&a, true);
                for v in &mut opts {
                    if v == "-T" {
                        *v = "-tt".into()
                    }
                }
                c.args(opts);
                c.arg(engine::remote(&args));
                c
            }
        };
        cmd.env("TERM", "xterm-256color");
        ssh::terminal(
            sessions.inner().clone(),
            key,
            session,
            size[0].min(600) as u16,
            size[1].min(250) as u16,
            output,
            cmd,
        )
        .map(|_| ())
    }
    .await;
    audit("docker_terminal", key, r.is_ok());
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirm_mutations_and_reject_ambiguous_targets() {
        let id = "a".repeat(64);
        let mut o = Options {
            ids: vec![id.clone()],
            ..Default::default()
        };
        for a in [
            "start",
            "stop",
            "restart",
            "write",
            "upload",
            "pull",
            "removeImage",
            "cleanImage",
            "pruneCache",
            "registryPush",
            "load",
            "deploy",
            "composeSave",
            "composeRestart",
            "composeStop",
            "create",
            "rebuild",
            "batchStart",
            "batchStop",
            "batchRestart",
        ] {
            assert!(verb(a, &id, &o).unwrap().is_some(), "{a}");
        }
        assert!(verb("removeVolume", "", &o).is_err());
        let volume = Options {
            name: "fixture-volume".into(),
            ..Default::default()
        };
        for change in ["volumeBackup", "volumeRestore"] {
            assert!(verb(change, "", &volume).unwrap().is_some());
            assert!(verb(change, &id, &volume).is_err());
            assert!(verb(change, "", &Options::default()).is_err());
        }
        assert!(verb("rebuild", "", &o).is_err());
        assert!(verb("read", "short", &o).is_err());
        assert!(resources::image("--force").is_err());
        o.ids.push(id);
        assert!(verb("batchStart", "", &o).is_err());
        assert_eq!(engine::quote("a'b"), "'a'\"'\"'b'");
    }
    #[test]
    fn config_rejects_flags_invalid_ports_and_pass_through_env() {
        let mut o = Options {
            name: "sample".into(),
            image: "demo:v1".into(),
            restart: "no".into(),
            mounts: "data:/data:ro".into(),
            ports: "8888:80".into(),
            env: "TEST=fixture".into(),
            ..Default::default()
        };
        assert!(!create::preview(&o).unwrap().contains("fixture"));
        o.env = "HOST_ENV".into();
        assert!(create::preview(&o).is_err());
        o.env.clear();
        o.ports = "0:100000".into();
        assert!(create::preview(&o).is_err());
        o.ports.clear();
        o.mounts = "data:/tmp,other=x".into();
        assert!(create::preview(&o).is_err());
    }
    #[tokio::test]
    #[ignore = "仅在本机生成一个随机标签的空测试镜像并移除"]
    async fn isolated_dockerfile_build() {
        let e = Engine::Local;
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("Dockerfile"),
            "FROM scratch\nARG MODE\nLABEL opshub.fixture=$MODE\n",
        )
        .unwrap();
        let o = Options {
            image: format!("dev-opshub-build-{}:local", uuid::Uuid::new_v4()),
            directory: folder.path().to_str().unwrap().to_owned(),
            text: "MODE=isolated".into(),
            ..Default::default()
        };
        let mut out = vec![];
        let log = e
            .pipe_logged(
                &build_args(&o).unwrap(),
                &[][..],
                &mut out,
                2000000,
                60,
                None,
            )
            .await
            .unwrap();
        let label = e
            .run(
                &[
                    "image",
                    "inspect",
                    "--format",
                    r#"{{index .Config.Labels "opshub.fixture"}}"#,
                    &o.image,
                ],
                &[],
            )
            .await;
        e.run(&["image", "rm", &o.image], &[]).await.unwrap();
        assert_eq!(label.unwrap().out.trim_ascii(), b"isolated");
        assert!(!log.is_empty() || !out.is_empty());
    }

    // 仅针对测试脚本生成并标记的临时容器，不读取宿主机其他容器。
    #[tokio::test]
    #[ignore]
    async fn docker_fixture_io() {
        let id = std::env::var("OPSHUB_DOCKER_FIXTURE").unwrap();
        check_id(&id).unwrap();
        let e = Engine::Local;
        let label = e
            .run(
                &[
                    "container",
                    "inspect",
                    "--format",
                    r#"{{index .Config.Labels "opshub.fixture"}}"#,
                    &id,
                ],
                &[],
            )
            .await
            .unwrap();
        assert_eq!(label.out, b"isolated\n");
        let config = comparison(&e, &id).await.unwrap();
        assert!(config["image"].is_string());
        assert!(config["mounts"].is_array());
        assert_eq!(config.as_object().unwrap().len(), 3);
        let mut o = Options {
            path: "/tmp".into(),
            ids: vec![id.clone()],
            ..Default::default()
        };
        let run = |a: &'static str| docker::operation(a, &id).unwrap();
        for action in ["details", "logs", "stats"] {
            docker::execute(&e, &run(action)).await.unwrap();
        }
        assert!(execute(&e, "files", &id, &o).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r[1] == "sample"));
        o.path = "/tmp/sample".into();
        let read = execute(&e, "read", &id, &o).await.unwrap();
        assert_eq!(read["text"], "before");
        o.revision = read["revision"].as_str().unwrap().into();
        o.text = "after".into();
        let saved = execute(&e, "write", &id, &o).await.unwrap();
        assert_eq!(execute(&e, "read", &id, &o).await.unwrap()["text"], "after");
        assert!(execute(&e, "write", &id, &o).await.is_err());
        o.path = saved["backup"].as_str().unwrap().into();
        assert_eq!(
            execute(&e, "read", &id, &o).await.unwrap()["text"],
            "before"
        );
        for action in ["batchLogs", "batchRestart", "batchStop", "batchStart"] {
            assert_eq!(execute(&e, action, "", &o).await.unwrap()["failed"], false);
        }
    }

    #[tokio::test]
    #[ignore]
    async fn docker_fixture_compose() {
        assert_eq!(
            std::env::var("OPSHUB_DOCKER_TEST").as_deref(),
            Ok("isolated")
        );
        let e = Engine::Local;
        let name = format!("dev-opshub-{}", uuid::Uuid::new_v4());
        let mut o=Options{name:name.clone(),text:format!("services:\n  fixture:\n    container_name: {name}\n    image: alpine:latest\n    network_mode: none\n    pull_policy: never\n    command: [sleep, '180']\n"),..Default::default()};
        let preview = execute(&e, "deployPlan", "", &o).await.unwrap();
        o.revision = preview["revision"].as_str().unwrap().into();
        o.services.push("fixture".into());
        execute(&e, "deploy", "", &o).await.unwrap();
        let output = e
            .run(&["container", "inspect", "--format", "{{.Id}}", &name], &[])
            .await
            .unwrap();
        let id = String::from_utf8(output.out).unwrap().trim().to_owned();
        check_id(&id).unwrap();
        o.ids.push(id.clone());
        let restart = execute(&e, "composeRestart", "", &o).await;
        let stop = execute(&e, "composeStop", "", &o).await;
        e.run(&["rm", "-f", &id], &[]).await.unwrap();
        assert_eq!(restart.unwrap()["failed"], false);
        assert_eq!(stop.unwrap()["failed"], false);
    }
    // 不拉取镜像，不挂载路径，不发布端口。清理仅按本次创建返回的完整 ID。
    #[tokio::test]
    #[ignore]
    async fn docker_fixture_rebuild() {
        assert_eq!(
            std::env::var("OPSHUB_DOCKER_TEST").as_deref(),
            Ok("isolated")
        );
        let e = Engine::Local;
        let o = Options {
            name: format!("dev-opshub-{}", uuid::Uuid::new_v4()),
            image: "alpine:latest".into(),
            restart: "no".into(),
            env: "FIXTURE_MODE=test".into(),
            ..Default::default()
        };
        let first = execute(&e, "create", "", &o).await.unwrap();
        let id = first["created"].as_str().unwrap();
        check_id(id).unwrap();
        let result = execute(&e, "rebuild", id, &o).await;
        let old = e
            .run(&["container", "inspect", "--format", "{{.Name}}", id], &[])
            .await;
        let cleanup = e.run(&["rm", "-f", id], &[]).await;
        let outcome = result.unwrap();
        let new = outcome["created"].as_str().unwrap();
        check_id(new).unwrap();
        e.run(&["rm", "-f", new], &[]).await.unwrap();
        cleanup.unwrap();
        assert_eq!(
            String::from_utf8(old.unwrap().out).unwrap().trim(),
            format!("/{}", outcome["backup"].as_str().unwrap())
        );
    }
}
