//! 服务操作仅接受单个普通单元名，禁用交互式提权和分页器。
use super::{managed::Links, tools::execute, uuid, Result};
use serde_json::{json, Value};
use tauri::State;
const SERVICES: &str = r#"export LC_ALL=C SYSTEMD_COLORS=0
systemctl --no-pager --plain --no-legend list-units --all --type=service || exit 1
echo '=files='
systemctl --no-pager --plain --no-legend list-unit-files --type=service || exit 1"#;
fn validate_unit(unit: &str) -> Result<()> {
    if unit.len() > 255
        || unit.len() <= 8
        || !unit.ends_with(".service")
        || unit.starts_with(['-', '.'])
        || !unit
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"._-@:".contains(&v))
    {
        return Err("仅支持单个标准服务名称".into());
    }
    Ok(())
}
fn command(action: &str, unit: &str) -> Result<(&'static str, String)> {
    let verb = match action {
        "start" => "启动",
        "stop" => "停止",
        "restart" => "重启",
        "enable" => "启用开机自启",
        "disable" => "关闭开机自启",
        _ => return Err("无效服务操作".into()),
    };
    validate_unit(unit)?;
    Ok((
        verb,
        format!("systemctl --no-ask-password --no-pager {action} -- {unit}"),
    ))
}
fn process_command(action: &str, key: &str) -> Result<String> {
    if !matches!(
        action,
        "processes" | "identify" | "processPorts" | "terminate"
    ) {
        return Err("无效进程操作".into());
    }
    if action != "processes" {
        let parts: Vec<_> = key.split(':').collect();
        if parts.len() != 3
            || parts.iter().any(|x| x.parse::<u64>().is_err())
            || parts[0].parse::<u32>().unwrap_or(0) < if action == "terminate" { 2 } else { 1 }
        {
            return Err("进程标识无效".into());
        }
    }
    Ok(format!(
        "python3 -I -c {} {} {}",
        super::engine::quote(include_str!("processes.py")),
        action,
        super::engine::quote(key)
    ))
}
async fn process(links: &Links, session: &str, action: &str, key: &str) -> Result<Value> {
    let live = links.get(session)?;
    let cmd = process_command(action, key)?;
    let a = &live.asset;
    let changed = "进程已变化、权限不足或无法访问 Linux /proc，请刷新";
    if action == "terminate" {
        let name = execute(&live.client, &process_command("identify", key)?, 8).await?;
        if name["code"] != 0 {
            return Err(changed.into());
        }
        let name: String = serde_json::from_str(name["output"].as_str().ok_or(changed)?.trim())
            .map_err(|_| changed)?;
        let dialog = rfd::AsyncMessageDialog::new()
            .set_title("再次确认结束进程")
            .set_description(format!(
                "{} · {}@{}:{} · {}\n{} · PID:启动标识 {}\n发送 SIGTERM，可能中断业务。",
                a.name,
                a.user,
                a.host,
                a.port,
                a.env,
                name.escape_default(),
                key
            ))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            .await;
        if dialog != rfd::MessageDialogResult::Ok {
            return Err("已取消".into());
        }
        if !std::sync::Arc::ptr_eq(&live, &links.get(session)?) {
            return Err("会话已变化".into());
        }
    }
    let result = execute(&live.client, &cmd, 15).await;
    if action == "terminate" {
        crate::audit(
            &format!("ssh_terminate process={key}"),
            uuid(&a.id)?,
            result.as_ref().is_ok_and(|v| v["code"] == 0),
        );
    }
    let result = result?;
    if result["code"] != 0 {
        return Err(if action == "processes" {
            "读取进程需要 Linux /proc 和 Python 3.6+"
        } else if result["code"] == 3 {
            "当前主机不支持 pidfd，请检查 Linux 内核和 Python 3.9+"
        } else {
            changed
        }
        .into());
    }
    if action == "terminate" {
        return Ok(json!({"sent":true}));
    }
    let out = result["output"].as_str().ok_or(changed)?;
    if action == "processPorts" {
        return serde_json::from_str(out).map_err(|_| changed.into());
    }
    let rows = out
        .split_terminator('\n')
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect::<Vec<_>>();
    Ok(json!({"rows":rows,"truncated":result["truncated"]}))
}
#[test]
fn validate_process() {
    for input in ["1:23:4", "0:1:2", "2", "-1:1:2", "3:2:4;exit", "2::1"] {
        assert!(process_command("terminate", input).is_err())
    }
    assert!(process_command("terminate", "12:12345:67890").is_ok());
}

fn disk_command(path: &str) -> Result<String> {
    if !path.starts_with('/')
        || path.len() > 4096
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| part == "..")
    {
        return Err("请输入不含上级跳转的绝对目录".into());
    }
    Ok(format!(
        "python3 -I -c {} {}",
        super::engine::quote(include_str!("disk-usage.py")),
        super::engine::quote(path)
    ))
}

#[test]
fn disk_path_is_a_single_absolute_argument() {
    for path in ["", "relative", "/tmp/../var", "/tmp/\n", "/tmp/\0"] {
        assert!(disk_command(path).is_err());
    }
    let path = "/a b/'demo'";
    assert!(disk_command(path)
        .unwrap()
        .ends_with(&super::engine::quote(path)));
}

#[tauri::command]
pub async fn ssh_host(
    links: State<'_, Links>,
    session: String,
    action: String,
    unit: String,
) -> Result<Value> {
    if matches!(action.as_str(), "processes" | "terminate" | "processPorts") {
        return process(&links, &session, &action, &unit).await;
    }
    let live = links.get(&session)?;
    let id = uuid(&live.asset.id)?;
    if matches!(
        action.as_str(),
        "forwardList" | "forwardOpen" | "forwardClose"
    ) {
        if action != "forwardList" {
            let detail = if action == "forwardOpen" {
                let (host, port) = super::tunnel::endpoint(&unit)?;
                format!("开启至 {host}:{port} 的本机转发")
            } else {
                let rows = super::tunnel::manage(&live, "forwardList", "").await?;
                let row = rows
                    .as_array()
                    .and_then(|a| a.iter().find(|v| v["id"] == unit))
                    .ok_or("转发已结束")?;
                format!(
                    "停止本机端口 {} 至 {}:{} 的转发",
                    row["local"], row["host"], row["port"]
                )
            };
            crate::backup::confirm(format!(
                "{} · {} · {detail}",
                live.asset.env, live.asset.name
            ))
            .await?;
            if !std::sync::Arc::ptr_eq(&live, &links.get(&session)?) {
                return Err("会话已变化".into());
            }
        }
        let result = super::tunnel::manage(&live, &action, &unit).await;
        return super::audited(&format!("ssh_{action}"), id, result);
    }
    if matches!(action.as_str(), "linuxInfo" | "linuxChange") {
        let o: Value = serde_json::from_str(&unit).map_err(|_| "参数异常")?;
        let op = o["op"].as_str().ok_or("操作无效")?;
        if unit.len() > 24000
            || !matches!(
                op,
                "report"
                    | "accounts"
                    | "last"
                    | "systemInfo"
                    | "renameBatch"
                    | "hashFiles"
                    | "keys"
                    | "newUser"
                    | "newGroup"
                    | "join"
                    | "leave"
                    | "keyAdd"
                    | "keyRemove"
                    | "chmod"
                    | "chown"
                    | "chgrp"
            )
        {
            return Err("操作无效".into());
        }
        let change = !matches!(
            op,
            "report" | "accounts" | "last" | "keys" | "systemInfo" | "hashFiles"
        );
        if change != (action == "linuxChange") {
            return Err("操作类型不符".into());
        }
        if change {
            let mut display = o.clone();
            if op == "keyAdd" {
                let key = o["value"].as_str().ok_or("公钥无效")?;
                if !key.starts_with("ssh-") {
                    return Err("仅支持 OpenSSH 公钥".into());
                }
                display["value"] = json!(format!(
                    "公钥尾部 …{}",
                    key.chars()
                        .rev()
                        .take(16)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect::<String>()
                ));
            }
            crate::backup::confirm(format!(
                "{} · {} · {} \n{} \n按当前用户权限立即执行，无法自动撤销",
                live.asset.env, live.asset.name, op, display
            ))
            .await?;
            if !std::sync::Arc::ptr_eq(&live, &links.get(&session)?) {
                return Err("会话已变化".into());
            }
        }
        let cmd = format!(
            "python3 -I -c {}",
            super::engine::quote(include_str!("linux-admin.py"))
        );
        let result = async {
            let data = super::tools::execute_input(&live.client, &cmd, 20, unit.as_bytes()).await?;
            if data["code"] != 0 || data["truncated"] != false {
                return Err("请核对 Linux 工具、权限和参数，可能存在部分完成的操作，请刷新".into());
            }
            serde_json::from_str(data["output"].as_str().unwrap_or(""))
                .map_err(|_| "主机返回格式无效".into())
        }
        .await;
        // 批量权限操作会返回逐项结果，部分失败也要计入审计。
        let complete = result.as_ref().is_ok_and(|value: &serde_json::Value| {
            !matches!(op, "renameBatch" | "chmod" | "chown" | "chgrp")
                || value.as_array().is_some_and(|rows| {
                    !rows.is_empty()
                        && rows
                            .iter()
                            .all(|row| row.as_str().is_some_and(|s| s.ends_with(" · 已完成")))
                })
        });
        crate::audit(&format!("ssh_{op}"), id, complete);
        return result;
    }
    if action == "cronSave" {
        let result = super::crontab::save(&links, &session, &live, &unit).await;
        return super::audited("ssh_cron_save", id, result);
    }
    if action == "crontab" {
        return super::crontab::list(&live).await;
    }
    if action == "diskUsage" {
        let data = execute(&live.client, &disk_command(&unit)?, 18).await?;
        if data["code"] == 2 {
            return Err("目录不可读，请检查路径、权限和符号链接".into());
        }
        if data["code"] != 0 || data["truncated"] != false {
            return Err("磁盘分析需要 Linux /proc 和 Python 3.7+，请检查运行环境".into());
        }
        return serde_json::from_str(data["output"].as_str().unwrap_or_default())
            .map_err(|_| "磁盘分析结果无效，请重试".into());
    }
    if action == "journal" {
        validate_unit(&unit)?;
        let cmd = format!("journalctl --no-pager -n 200 -o short-iso --unit={unit}");
        let data = execute(&live.client, &cmd, 12).await?;
        if data["code"] != 0 {
            return Err("无法读取系统日志，请检查账号权限".into());
        }
        return Ok(data);
    }
    if action == "processUnit" {
        let pid = unit
            .parse::<u32>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or("无效 PID")?;
        let cmd = format!("cat /proc/{pid}/comm && cat /proc/{pid}/cgroup");
        let data = execute(&live.client, &cmd, 8).await?;
        if data["code"] != 0 {
            return Err("进程已退出或无权限".into());
        }
        let mut lines = data["output"].as_str().unwrap_or_default().lines();
        let name = lines.next().unwrap_or_default();
        let service = lines
            .flat_map(|line| line.split('/'))
            .find(|v| validate_unit(v).is_ok())
            .unwrap_or_default();
        return Ok(json!({"name":name,"service":service}));
    }
    if matches!(action.as_str(), "services" | "ports") {
        let cmd = if action == "services" {
            SERVICES
        } else {
            "LC_ALL=C ss -H -lntup"
        };
        let data = execute(&live.client, cmd, 12).await?;
        if data["code"] != 0 {
            return Err(if action == "services" {
                "无法读取 systemd，请检查系统及权限"
            } else {
                "无法读取监听端口，请检查 ss 及权限"
            }
            .into());
        }
        return Ok(data);
    }
    let (verb, cmd) = command(&action, &unit)?;
    let a = &live.asset;
    let dialog = rfd::AsyncMessageDialog::new()
        .set_title("再次确认服务操作")
        .set_description(format!(
            "{} · {}\n{}@{}:{}\n{} {}\n可能中断业务或影响下次启动。",
            a.name, a.env, a.user, a.host, a.port, verb, unit
        ))
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            verb.into(),
            "取消".into(),
        ))
        .show()
        .await;
    if !matches!(dialog,rfd::MessageDialogResult::Custom(ref s) if s==verb)
        && dialog != rfd::MessageDialogResult::Ok
    {
        return Err("已取消操作".into());
    }
    if !std::sync::Arc::ptr_eq(&live, &links.get(&session)?) {
        return Err("会话已变化".into());
    }
    let result = execute(&live.client, &cmd, 30).await;
    let success = result.as_ref().is_ok_and(|r| r["code"] == 0);
    crate::audit(&format!("ssh_service_{action} unit={unit}"), id, success);
    result?;
    if !success {
        return Err("systemd 未成功完成操作，请核对服务状态和当前账号权限".into());
    }
    Ok(json!({"code":0}))
}
#[test]
fn service_command_is_single_target() {
    assert!(command("restart", "app@worker.service").is_ok());
    for unit in [
        "-a.service",
        "x;id.service",
        "*.service",
        "a b.service",
        "a.socket",
        "../app.service",
    ] {
        assert!(command("start", unit).is_err())
    }
    assert!(command("kill", "app.service").is_err());
}
