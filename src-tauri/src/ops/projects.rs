use super::{audited, uuid, Result, Sessions};
use crate::{project_keys, service::Service, sql_session};
use serde_json::Value;
use tauri::State;

#[tauri::command]
pub fn project_management(service: State<Service>, project: String) -> Result<Value> {
    service.db.management(&project)
}
#[tauri::command]
pub fn project_archive(project: String, restore: bool) -> Result<()> {
    let id = uuid(&project)?;
    let action = if restore {
        "project_restore"
    } else {
        "project_archive"
    };
    audited(action, id, project_keys::live()?.archive(&project, restore))
}
#[tauri::command]
pub fn project_forget(service: State<Service>, project: String, id: String) -> Result<()> {
    audited(
        "project_forget",
        uuid(&id)?,
        (|| {
            project_keys::guard(&project)?;
            let _credentials = service.credentials.lock().map_err(|_| "凭据正在使用")?;
            if let Some(old) = service.db.forget_secret(&project, &id)? {
                service.links.forget(&old);
            }
            Ok(())
        })(),
    )
}

#[tauri::command]
pub fn project_link(
    service: State<Service>,
    sessions: State<Sessions>,
    sql: State<sql_session::Pool>,
    connection: String,
    source: String,
    project: String,
    members: Vec<String>,
) -> Result<()> {
    let root = uuid(&connection)?;
    let result = (|| {
        let _bin = service
            .bin
            .lock
            .try_lock()
            .map_err(|_| "请等待回收操作完成")?;
        let transfer = service.transfer.try_lock().map_err(|_| "请等待传输完成")?;
        let edit = service.bin.edit.lock().map_err(|_| "请等待编辑完成")?;
        let _credentials = service.credentials.lock().map_err(|_| "凭据正在使用")?;
        let old = service.db.move_group(
            project_keys::live()?,
            &connection,
            &source,
            &project,
            members,
            |row| {
                let id = &row.id;
                if let Some(a) = &row.asset {
                    if sessions.active(id)? || service.links.active(id)? {
                        return Err("请先关闭关联 SSH 或 Docker 会话".into());
                    }
                    if a.kind == "ssh" {
                        service.pool.evict_idle(id)?;
                    }
                } else if service
                    .sessions
                    .lock()
                    .map_err(|_| "连接正忙")?
                    .contains_key(id)
                    || sql.active(id)
                    || transfer.as_ref().is_some_and(|p| p.uses(id))
                    || edit
                        .as_ref()
                        .is_some_and(|p| crate::scope::root(&p.id) == id)
                {
                    return Err("请先断开关联数据库连接，结束事务并处理待提交操作".into());
                }
                Ok(())
            },
        )?;
        for host in old {
            service.links.forget(&host);
        }
        Ok(())
    })();
    audited("project_link", root, result)
}

#[tauri::command]
pub fn project_lock_current(
    service: State<Service>,
    sessions: State<Sessions>,
    sql: State<sql_session::Pool>,
    project: String,
) -> Result<()> {
    use zeroize::Zeroize;
    let target = if project.is_empty() {
        uuid::Uuid::nil()
    } else {
        uuid(&project)?
    };
    let result = (|| {
        // 与移动项目资源使用相同的加锁顺序。在撤销密钥前核实会话，避免中断事务。
        let _bin = service
            .bin
            .lock
            .try_lock()
            .map_err(|_| "请等待回收操作完成")?;
        let transfer = service.transfer.try_lock().map_err(|_| "请等待传输完成")?;
        let edit = service.bin.edit.try_lock().map_err(|_| "请等待编辑完成")?;
        let _credentials = service
            .credentials
            .try_lock()
            .map_err(|_| "凭据正在使用，请稍后重试")?;
        let members = service.db.project_members(&project)?;
        for member in &members {
            let id = &member.id;
            if member.asset.is_some() {
                if sessions.active(id)? || service.links.active(id)? {
                    return Err("请先关闭当前项目的 SSH 或 Docker 会话".into());
                }
            } else if sql.active(id)
                || transfer.as_ref().is_some_and(|p| p.uses(id))
                || edit
                    .as_ref()
                    .is_some_and(|p| crate::scope::root(&p.id) == id)
            {
                return Err("请先关闭当前项目的查询结果、结束事务并处理待提交操作".into());
            }
        }
        for member in &members {
            if member.asset.as_ref().is_some_and(|a| a.kind == "ssh") {
                service.pool.evict_idle(&member.id)?;
            }
        }
        let mut passwords = service.sessions.lock().map_err(|_| "连接正忙")?;
        project_keys::live()?.lock_current(&project)?;
        for member in members {
            if let Some(host) = member.asset {
                service.links.forget(&host);
            } else if let Some(mut password) = passwords.remove(&member.id) {
                password.zeroize();
            }
        }
        Ok(())
    })();
    audited("project_lock_current", target, result)
}
