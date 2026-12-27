use super::{uuid, Result};
use crate::{audit, project_keys, service::Service};
use std::time::{Duration, Instant};
use tauri::State;

fn check_scope(project: &str, env: &str, owner: &str, actual: &str) -> Result<()> {
    if project != owner || env != actual || !matches!(env, "local" | "dev" | "prod") {
        return Err("资源归属已变更，请刷新".into());
    }
    Ok(())
}

pub(crate) async fn probe(
    s: &Service,
    project: &str,
    env: &str,
    id: &str,
    kind: &str,
) -> Result<()> {
    if kind == "database" {
        let (profile, password) = {
            let _lock = s.credentials.lock().map_err(|_| "连接正忙")?;
            let (profile, remember) = s.db.get(id)?;
            check_scope(project, env, &s.db.owner(id)?, &profile.env)?;
            let password = s.session_secret(id, remember)?;
            (profile, password)
        };
        s.run(&profile, &password, "test", "").await?;
        return Ok(());
    }
    let asset = s.db.asset(id, kind)?;
    check_scope(project, env, &asset.project, &asset.env)?;
    match kind {
        "ssh" => {
            if asset.ssh.as_ref().is_none_or(|o| o.fingerprint.is_empty()) {
                return Err("请先核验指纹".into());
            }
            // 打开独立通道验证会话，不向用户终端写入字符或执行命令。
            let client = match s.links.matching(&asset)? {
                Some(c) => c,
                None => std::sync::Arc::new(s.links.login(&asset, String::new()).await?.0),
            };
            let channel = client
                .channel_open_session()
                .await
                .map_err(|_| "SSH 通道不可用")?;
            channel.close().await.map_err(|_| "SSH 通道异常")?;
        }
        "docker" => {
            let host = s.db.docker_host(&asset)?;
            if host.as_ref().is_some_and(|a| a.ssh.is_none()) {
                return Err("请先核验指纹".into());
            }
            let engine = s.pool.open(host.as_ref(), &s.links, String::new()).await?;
            let version = engine
                .run(&["version", "--format", "{{.Server.Version}}"], &[])
                .await?;
            if version.out.iter().all(u8::is_ascii_whitespace) {
                return Err("引擎未响应".into());
            }
        }
        _ => return Err("不支持此资源".into()),
    }
    Ok(())
}

#[tauri::command]
pub async fn resource_health(
    service: State<'_, Service>,
    project: String,
    env: String,
    id: String,
    kind: String,
) -> Result<u64> {
    let target = uuid(&id)?;
    project_keys::guard(&project)?;
    let start = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(24),
        probe(&service, &project, &env, &id, &kind),
    )
    .await;
    audit("resource_health", target, matches!(result, Ok(Ok(()))));
    match result {
        Ok(Ok(())) => Ok(start.elapsed().as_millis() as u64),
        Err(_) => Err("检测超时".into()),
        Ok(Err(e)) => Err(match e.as_str() {
            "需要重新认证" | "请先核验指纹" | "资源归属已变更，请刷新" => e,
            _ if e.contains("指纹") => "请核对主机指纹".into(),
            _ if e.contains("堡垒机") => "请检查堡垒机会话".into(),
            _ if e.contains("密码") || e.contains("认证") => "请重新认证".into(),
            _ => "检测失败，请检查连接配置和服务状态".into(),
        }),
    }
}

#[test]
fn rejects_stale_targets() {
    assert!(check_scope("", "local", "", "local").is_ok());
    assert!(check_scope("p", "local", "", "local").is_err());
    assert!(check_scope("p", "dev", "p", "prod").is_err());
}
