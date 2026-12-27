use super::*;

pub(super) fn name(n: &str) -> Result<&str> {
    if n.len() > 128
        || !n.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !n
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err("请检查资源名称".into());
    }
    Ok(n)
}
pub(super) fn image(n: &str) -> Result<&str> {
    if n.len() > 300
        || !n.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !n
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"./:_-@".contains(&c))
    {
        return Err("镜像名称或版本无效".into());
    }
    Ok(n)
}
fn rows(bytes: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(bytes).map_err(|_| "无效的 Docker 输出")?;
    Ok(
        json!({"rows":text.lines().filter(|s|!s.is_empty()).map(|s|s.split('\t').collect::<Vec<_>>()).collect::<Vec<_>>() }),
    )
}
async fn batch(e: &Engine, action: &str, o: &Options) -> Result<Value> {
    let cmd = match action {
        "batchStart" => "start",
        "batchStop" | "composeStop" => "stop",
        "batchRestart" | "composeRestart" => "restart",
        "batchLogs" => "logs",
        _ => return Err("不支持的批量操作".into()),
    };
    let project = if action.starts_with("compose") {
        Some(name(&o.name)?)
    } else {
        None
    };
    let mut results = vec![];
    let mut failed = false;
    for id in &o.ids {
        let r = async {
            if let Some(group) = project {
                let label = e
                    .run(
                        &[
                            "container",
                            "inspect",
                            "--format",
                            r#"{{index .Config.Labels "com.docker.compose.project"}}"#,
                            id,
                        ],
                        &[],
                    )
                    .await?;
                if String::from_utf8_lossy(&label.out).trim() != group {
                    return Err("项目归属已变化，已跳过".into());
                }
            }
            let data = docker::execute(e, &docker::operation(cmd, id)?).await?;
            Ok::<_, String>(data)
        }
        .await;
        if cmd != "logs" {
            audit(
                &format!("docker_{cmd}_{}", &id[..12]),
                uuid::Uuid::parse_str(&id[..32]).map_err(|_| "容器编号无效")?,
                r.is_ok(),
            );
        }
        match r {
            Ok(data) => {
                let logs = data["logs"].as_str().unwrap_or("");
                let mut pos = logs.len().saturating_sub(65536);
                while !logs.is_char_boundary(pos) {
                    pos += 1
                }
                results.push(json!({"id":id,"ok":true,"logs":&logs[pos..],"truncated":pos>0}));
            }
            Err(error) => {
                failed = true;
                results.push(json!({"id":id,"ok":false,"error":error}));
            }
        }
    }
    Ok(json!({"results":results,"failed":failed}))
}
pub(super) async fn execute(e: &Engine, action: &str, o: &Options) -> Result<Value> {
    let filter;
    let args = match action {
        "diskSummary" => vec![
            "system",
            "df",
            "--format",
            r#"{{.Type}}\t{{.TotalCount}}\t{{.Active}}\t{{.Size}}\t{{.Reclaimable}}"#,
        ],
        "diskImages" => vec![
            "system",
            "df",
            "-v",
            "--format",
            r#"{{range .Images}}{{.Repository}}\t{{.Tag}}\t{{.Containers}}\t{{.UniqueSize}}\t{{.SharedSize}}\t{{.ID}}\n{{end}}"#,
        ],
        "images" => vec![
            "image",
            "ls",
            "--no-trunc",
            "--format",
            r#"{{.Repository}}\t{{.Tag}}\t{{.Size}}\t{{.CreatedSince}}\t{{.ID}}"#,
        ],
        "pull" => vec!["pull", image(&o.image)?],
        "pruneCache" => vec!["builder", "prune", "--filter", "until=168h", "--force"],
        "removeImage" | "cleanImage" => {
            if action == "cleanImage" {
                let used = e
                    .run(
                        &["ps", "-aq", "--filter", &format!("ancestor={}", o.revision)],
                        &[],
                    )
                    .await?;
                if !used.out.is_empty() {
                    return Err("已有容器引用该镜像，已跳过".into());
                }
            }
            let reference = image(&o.image)?;
            let current = e
                .run(&["image", "inspect", "--format", "{{.Id}}", reference], &[])
                .await?;
            if o.revision.is_empty() || String::from_utf8_lossy(&current.out).trim() != o.revision {
                return Err("镜像标签已指向其他版本，请刷新后核对".into());
            }
            vec!["image", "rm", "--no-prune", reference]
        }
        "networks" => vec![
            "network",
            "ls",
            "--format",
            r#"{{.Name}}\t{{.Driver}}\t{{.Scope}}\t{{.ID}}"#,
        ],
        "network" => vec![
            "network",
            "inspect",
            "--format",
            r#"{{range .Containers}}{{printf "%s\t%s\t%s\n" .Name .IPv4Address .IPv6Address}}{{end}}"#,
            name(&o.name)?,
        ],
        "volumes" => vec![
            "system",
            "df",
            "-v",
            "--format",
            r#"{{range .Volumes}}{{.Name}}\t{{.Driver}}\t{{.Size}}\t{{.Links}}\n{{end}}"#,
        ],
        "volume" => {
            filter = format!("volume={}", name(&o.name)?);
            let ps = e
                .run(&["ps", "-aq", "--no-trunc", "--filter", &filter], &[])
                .await?;
            let ids = String::from_utf8(ps.out).map_err(|_| "无效的容器列表")?;
            if ids.trim().is_empty() {
                return rows(&[]);
            }
            let template = format!(
                r#"{{{{ $c := .Name }}}}{{{{range .Mounts}}}}{{{{if eq .Name "{}"}}}}{{{{printf "%s\t%s\t%t\n" $c .Destination .RW}}}}{{{{end}}}}{{{{end}}}}"#,
                o.name
            );
            let mut args = vec!["container", "inspect", "--format", &template];
            for id in ids.lines() {
                check_id(id)?;
                args.push(id)
            }
            return rows(&e.run(&args, &[]).await?.out);
        }
        "projects" => {
            let raw = e
                .run(&["compose", "ls", "--all", "--format", "json"], &[])
                .await?;
            let mut list: Vec<Value> =
                serde_json::from_slice(&raw.out).map_err(|_| "请检查 Docker Compose v2 版本")?;
            rollout::compose::resolve_sources(e, &mut list).await?;
            return Ok(
                json!({"rows":list.iter().map(|p|["Name","Status","ConfigFiles"].map(|k|p[k].as_str().unwrap_or(""))).collect::<Vec<_>>() }),
            );
        }
        "deployPlan" | "deploy" => return deployment::execute(e, o, action == "deploy").await,
        _ => return batch(e, action, o).await,
    };
    let output = e.run(&args, &[]).await?;
    if action == "network" {
        // 新版 CLI 用无效前缀表示未分配的地址。
        return rows(
            String::from_utf8_lossy(&output.out)
                .replace("\tinvalid Prefix", "\t")
                .as_bytes(),
        );
    }
    rows(&output.out)
}
