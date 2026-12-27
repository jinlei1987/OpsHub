use super::*;

fn processes(text: &str) -> Result<Value> {
    let mut lines = text.lines();
    let header = lines.next().ok_or("没有进程信息")?;
    if header.split_whitespace().count() != 7 || !header.starts_with("PID") {
        return Err("引擎不支持进程资源列".into());
    }
    let mut rows = Vec::new();
    for line in lines.take(2000) {
        let parts: Vec<_> = line.split_whitespace().collect();
        if parts.len() < 7
            || parts[..2].iter().any(|v| v.parse::<u32>().is_err())
            || parts[3..6].iter().any(|v| v.parse::<f64>().is_err())
        {
            return Err("引擎返回的进程列不完整".into());
        }
        rows.push(json!([
            parts[0],
            parts[1],
            parts[2],
            parts[3],
            parts[4],
            parts[5],
            parts[6..].join(" ")
        ]));
    }
    Ok(json!({"rows":rows}))
}

// 只重建可公开选项。绝不将原始 inspect、环境值、挂载源或自定义命令行送到前端。
fn template(v: &Value) -> Result<Value> {
    let h = &v["HostConfig"];
    let mut args = vec![
        "docker run -d".to_string(),
        format!("--name {}", engine::quote(cname(v)?)),
    ];
    let mut omitted = Vec::new();
    if let Ok(policy) = restart(v) {
        args.push(format!("--restart {}", engine::quote(&policy)))
    }
    if let Some(net) = h["NetworkMode"]
        .as_str()
        .filter(|n| resources::name(n).is_ok())
    {
        args.push(format!("--network {}", engine::quote(net)));
    }
    if let Some(ports) = h["PortBindings"].as_object() {
        for (port, bindings) in ports {
            for bind in bindings.as_array().ok_or(INVALID)? {
                let ip = string(bind, "HostIp")?;
                let prefix = if ip.is_empty() {
                    String::new()
                } else if ip.contains(':') {
                    format!("[{ip}]:")
                } else {
                    format!("{ip}:")
                };
                let host = string(bind, "HostPort")?;
                args.push(format!(
                    "-p {}",
                    engine::quote(&format!("{prefix}{host}:{port}"))
                ));
            }
        }
    }
    if v["Config"]["Env"].as_array().is_some_and(|a| !a.is_empty()) {
        args.push("--env-file './container.env'".into());
        omitted.push("环境变量值（请自行准备 container.env）");
    }
    if v["Mounts"].as_array().is_some_and(|a| !a.is_empty()) {
        omitted.push("挂载路径")
    }
    if !v["Config"]["Cmd"].is_null() || !v["Config"]["Entrypoint"].is_null() {
        omitted.push("入口和参数（使用镜像默认值）")
    }
    let image = string(&v["Config"], "Image")?;
    args.push(engine::quote(
        resources::image(image).unwrap_or(string(v, "Image")?),
    ));
    Ok(json!({"text":args.join(" "),"omitted":omitted}))
}
pub(in crate::ops::containers) async fn run(
    e: &Engine,
    action: &str,
    id: &str,
    o: &Options,
) -> Result<Value> {
    check_id(id)?;
    if action == "processes" {
        let out = e
            .run(&["top", id, "-eo", "pid,ppid,user,pcpu,pmem,rss,comm"], &[])
            .await?;
        return processes(&String::from_utf8_lossy(&out.out));
    }
    let v = inspect_container(e, id).await?;
    if action == "launchTemplate" {
        return template(&v);
    }
    if cname(&v)? != o.name || state(&v)? != o.revision {
        return Err(STALE.into());
    }
    match action {
        "rename" => {
            independent(&v)?;
            e.run(&["rename", id, resources::name(&o.service)?], &[])
                .await?;
        }
        "pause" if state(&v)? == "running" => {
            e.run(&["pause", id], &[]).await?;
        }
        "unpause" if state(&v)? == "paused" => {
            e.run(&["unpause", id], &[]).await?;
        }
        _ => return Err(STALE.into()),
    }
    let after = inspect_container(e, id)
        .await
        .map_err(|_| "操作已发送，无法确认结果，请刷新")?;
    let done = match action {
        "rename" => cname(&after)? == o.service,
        "pause" => state(&after)? == "paused",
        _ => state(&after)? == "running",
    };
    if !done {
        return Err("操作已发送，状态与预期不符，请刷新核对".into());
    }
    Ok(json!({"ok":true}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_only_and_no_config_values() {
        let output =
            processes("PID PPID USER %CPU %MEM RSS COMMAND\n1 0 root 3.4 1.2 720 test worker")
                .unwrap();
        assert_eq!(output["rows"][0][6], "test worker");
        let data = json!({"Name":"/demo","Image":"sha256:123","Config":{"Image":"redis:7","Env":["A=private-value"],"Cmd":["private-value"]},"Mounts":[{"Source":"private-value"}]});
        let result = template(&data).unwrap().to_string();
        assert!(result.contains("redis:7") && !result.contains("private-value"));
    }
}
