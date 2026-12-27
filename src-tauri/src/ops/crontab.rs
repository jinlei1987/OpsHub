// 只读取当前 SSH 用户的 crontab。环境赋值、注释、未识别行均不传给界面。
use super::{managed::Live, tools::execute, Result};
use serde_json::{json, Value};
const READ: &str = "LC_ALL=C crontab -l";
fn field(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"*/,-".contains(&c))
}
fn parse(text: &str) -> Value {
    let mut jobs = Vec::new();
    let mut omitted = 0;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut rest = line;
        let mut fields = vec![];
        let count = if line.starts_with('@') { 1 } else { 5 };
        for _ in 0..count {
            if let Some((part, r)) = rest.split_once(char::is_whitespace) {
                fields.push(part);
                rest = r.trim_start();
            }
        }
        if fields.len() != count
            || rest.is_empty()
            || if count == 1 {
                !matches!(
                    fields[0],
                    "@yearly"
                        | "@annually"
                        | "@monthly"
                        | "@weekly"
                        | "@daily"
                        | "@midnight"
                        | "@hourly"
                        | "@reboot"
                )
            } else {
                !fields.iter().all(|s| field(s))
            }
        {
            omitted += 1;
            continue;
        }
        let lower = rest.to_ascii_lowercase();
        let visible = crate::privacy::safe_text(rest)
            && ![
                "bearer",
                "key=",
                "-p ",
                "-u ",
                "://",
                "passwd",
                "cookie",
                "authorization",
                "--key",
                "pwd=",
            ]
            .iter()
            .any(|v| lower.contains(v));
        jobs.push(
            json!({"number":i+1,"schedule":fields.join(" "),"command":visible.then_some(rest)}),
        )
    }
    let revision = ring::digest::digest(&ring::digest::SHA256, text.as_bytes())
        .as_ref()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>();
    json!({"revision":revision,"jobs":jobs,"omitted":omitted})
}
pub(super) async fn list(live: &Live) -> Result<Value> {
    let data = execute(&live.client, READ, 10).await?;
    let value = data["output"].as_str().ok_or("返回格式异常")?;
    if data["truncated"] != false || value.contains('\u{fffd}') {
        return Err("任务表超出 64 KiB 或编码不兼容".into());
    }
    if data["code"] == 1 && value.trim().starts_with("no crontab for ") {
        return Ok(parse(""));
    }
    if data["code"] != 0 {
        return Err("无法读取当前用户的 crontab，请检查安装和权限".into());
    }
    Ok(parse(value))
}
#[test]
fn crontab_hides_assignments_and_preserves_line_numbers() {
    let value=parse("# comment\nMAILTO=test\n@daily echo ok\n*/5 0 * * MON-FRI example --token=hidden\ninvalid input");
    assert_eq!(value["omitted"], 2);
    assert_eq!(value["jobs"][0]["number"], 3);
    assert_eq!(value["jobs"][0]["command"], "echo ok");
    assert!(value["jobs"][1]["command"].is_null());
    assert!(!value.to_string().contains("hidden"));
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    number: usize,
    revision: String,
    line: String,
    remove: bool,
}
fn validate(update: &Update, current: &Value) -> Result<()> {
    if current["revision"] != update.revision {
        return Err("任务表已变化，请刷新后核对".into());
    }
    if update.number != 0
        && !current["jobs"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|j| j["number"] == update.number && j["command"].is_string())
        })
    {
        return Err("该任务不可编辑".into());
    }
    if update.remove {
        if update.number == 0 || !update.line.is_empty() {
            return Err("删除目标无效".into());
        }
    } else if update.line.len() > 998
        || update.line.contains(char::is_control)
        || !parse(&update.line)["jobs"][0]["command"].is_string()
    {
        return Err("仅支持单行非敏感任务，请检查表达式与命令".into());
    }
    Ok(())
}
pub(super) async fn save(
    links: &super::managed::Links,
    session: &str,
    live: &std::sync::Arc<Live>,
    input: &str,
) -> Result<Value> {
    let update: Update = serde_json::from_str(input).map_err(|_| "任务参数无效")?;
    validate(&update, &list(live).await?)?;
    let a = &live.asset;
    let verb = if update.remove {
        "删除"
    } else if update.number == 0 {
        "新增"
    } else {
        "修改"
    };
    let dialog=rfd::AsyncMessageDialog::new().set_title("再次确认定时任务").set_description(format!("{} · {} · {}@{}:{}\n{}当前用户的任务 {} \n{}\n按主机时间执行，原表备份在 ~/.opshub-cron/",a.env,a.name,a.user,a.host,a.port,verb,update.number,update.line)).set_buttons(rfd::MessageButtons::OkCancel).show().await;
    if dialog != rfd::MessageDialogResult::Ok {
        return Err("已取消".into());
    }
    if !std::sync::Arc::ptr_eq(live, &links.get(session)?) {
        return Err("会话已变化".into());
    }
    let command = format!(
        "python3 -I -c {}",
        super::engine::quote(include_str!("cron-save.py"))
    );
    let reply = super::tools::execute_input(&live.client, &command, 20, input.as_bytes()).await?;
    let file = reply["output"].as_str().unwrap_or_default().trim();
    match reply["code"].as_i64() {
        Some(0)
            if file.starts_with("backup-")
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) =>
        {
            Ok(json!({"backup":format!("~/.opshub-cron/{file}")}))
        }
        Some(4) => Err("任务表已发生变化，未写入".into()),
        Some(5) => Err("任务表过大或未发生修改".into()),
        Some(6) => Err("安装或回读校验失败，请核对当前任务和 ~/.opshub-cron/ 备份".into()),
        _ => Err("请检查 Python 3.7+、备份目录权限和 crontab 状态".into()),
    }
}
