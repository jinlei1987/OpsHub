//! 只响应手动请求。WebView 只能提交已检查的版本，不能指定下载地址、签名或安装路径。
use crate::service::Service;
use serde_json::{json, Value};
use std::{sync::Mutex, time::Duration};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::oneshot;
use uuid::Uuid;

const BUSY: &str = "已有更新任务进行中";
const RETRY: &str = "版本信息已失效，请重新检查更新";
const PENDING: &str = "请先保存修改、结束事务和任务并断开活动会话，再更新。";

#[derive(Default)]
pub struct Updates {
    // 锁覆盖检查、下载和安装，避免另一个请求在确认后替换更新对象。
    offer: tokio::sync::Mutex<Option<Update>>,
    cancel: Mutex<Option<oneshot::Sender<()>>>,
}

fn official(version: &str, url: &str) -> bool {
    let Ok(v) = version.parse::<semver::Version>() else {
        return false;
    };
    if !v.pre.is_empty() || !v.build.is_empty() {
        return false;
    }
    let suffix = if cfg!(windows) {
        "Windows-x64-setup.exe"
    } else {
        "macOS-arm64.app.tar.gz"
    };
    url == format!(
        "https://github.com/jinlei1987/OpsHub/releases/download/v{v}/OpsHub-{v}-{suffix}"
    )
}

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    state: State<'_, Updates>,
) -> Result<Option<Value>, String> {
    let mut offer = state.offer.try_lock().map_err(|_| BUSY)?;
    *offer = None;
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| "无法初始化更新服务")?;
    let next = tokio::time::timeout(Duration::from_secs(20), updater.check())
        .await
        .map_err(|_| "检查更新超时，请稍后重试")?
        .map_err(|_| "无法读取正式版信息，请检查 GitHub 网络连接后重试")?;
    let Some(update) = next else { return Ok(None) };
    if !official(&update.version, update.download_url.as_str()) {
        return Err("更新来源或版本不符合正式版要求".into());
    }
    let summary = json!({"version": update.version, "notes": update.body.as_deref().unwrap_or_default().chars().take(3000).collect::<String>()});
    *offer = Some(update);
    Ok(Some(summary))
}

fn idle(app: &AppHandle, service: &Service) -> Result<(), String> {
    if crate::workspace::pending()
        || app.state::<crate::ops::Sessions>().pending()
        || app.state::<crate::ops::files::transfer::Jobs>().pending()
        || app.state::<crate::sql_session::Pool>().pending()
        || !service.running.lock().unwrap().is_empty()
    {
        return Err(PENDING.into());
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_update(state: State<Updates>) {
    if let Some(cancel) = state.cancel.lock().unwrap().take() {
        let _ = cancel.send(());
    }
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, Updates>,
    service: State<'_, Service>,
    version: String,
    progress: Channel<Value>,
) -> Result<(), String> {
    let mut offer = state.offer.try_lock().map_err(|_| BUSY)?;
    let update = offer
        .as_ref()
        .filter(|v| v.version == version)
        .ok_or(RETRY)?;
    idle(&app, &service)?;
    let (tx, rx) = oneshot::channel();
    *state.cancel.lock().unwrap() = Some(tx);
    let mut bytes = 0usize;
    let mut sent = 0;
    let download = update.download(
        |n, total| {
            bytes += n;
            if sent == 0 || bytes - sent >= 512 * 1024 {
                sent = bytes;
                let _ = progress.send(json!({"received":bytes,"total":total}));
            }
        },
        || {},
    );
    let result = tokio::select! {
        biased;
        _ = rx => Err("已取消下载"),
        data = download => data.map_err(|_| "下载失败或签名验证未通过，请重新检查更新"),
    };
    if state.cancel.lock().unwrap().take().is_none() {
        return Err("已取消下载".into());
    }
    let data = result?;
    idle(&app, &service)?;
    let update = offer.take().ok_or(RETRY)?;
    let backups = app.state::<crate::backup::Jobs>();
    if !backups.reserve_update() {
        return Err("请等待数据库备份或恢复完成后再更新".into());
    }
    let _ = progress.send(json!({"installing":true}));
    let id = Uuid::new_v4();
    // Windows 安装程序启动后会退出当前进程，先记录已验签的安装请求。
    crate::audit("workspace_update_verified", id, true);
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(data)).await;
    let ok = matches!(installed, Ok(Ok(())));
    crate::audit("workspace_update_install", id, ok);
    if !ok {
        backups.release_update();
        return Err("安装更新失败，请检查安装目录权限或从 GitHub 下载正式版。".into());
    }
    app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_must_match_version_platform_and_origin() {
        let suffix = if cfg!(windows) {
            "Windows-x64-setup.exe"
        } else {
            "macOS-arm64.app.tar.gz"
        };
        let url = format!(
            "https://github.com/jinlei1987/OpsHub/releases/download/v1.2.3/OpsHub-1.2.3-{suffix}"
        );
        assert!(official("1.2.3", &url));
        assert!(!official("1.2.4", &url));
        assert!(!official(
            "1.2.3",
            &url.replace("github.com", "mirror.invalid")
        ));
        assert!(!official("1.2.3-beta", &url.replace("1.2.3", "1.2.3-beta")));
        assert!(!official("1.2.3", &url.replace(suffix, "unsigned.zip")));
    }
}
