use super::*;
fn events(bytes: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let mut rows = Vec::new();
    for line in text.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        if let [at, id, action, name] = fields.as_slice() {
            if at.parse::<u64>().is_ok()
                && check_id(id).is_ok()
                && resources::name(name).is_ok()
                && matches!(
                    *action,
                    "create"
                        | "start"
                        | "stop"
                        | "die"
                        | "destroy"
                        | "kill"
                        | "oom"
                        | "restart"
                        | "pause"
                        | "unpause"
                        | "rename"
                        | "update"
                        | "health_status: healthy"
                        | "health_status: unhealthy"
                        | "health_status: starting"
                )
            {
                rows.push(json!([at, id, action, name]));
            }
        }
    }
    Ok(json!(rows))
}
pub(super) async fn timeline(e: &Engine) -> Result<Value> {
    let until = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| INVALID)?
        .as_secs();
    const FORMAT: &str = r#"{{.TimeNano}}{{"\t"}}{{.Actor.ID}}{{"\t"}}{{.Action}}{{"\t"}}{{index .Actor.Attributes "name"}}"#;
    let out = e
        .run(
            &[
                "events",
                "--since",
                &until.saturating_sub(300).to_string(),
                "--until",
                &until.to_string(),
                "--filter",
                "type=container",
                "--format",
                FORMAT,
            ],
            &[],
        )
        .await?;
    events(&out.out)
}
fn remote_digest<'a>(data: &'a Value, image: &Value) -> Result<&'a str> {
    let entries = data
        .as_array()
        .map_or(std::slice::from_ref(data), Vec::as_slice);
    let mut found = None;
    for entry in entries {
        let platform = &entry["Descriptor"]["platform"];
        if platform.is_null() {
            if entries.len() != 1 {
                continue;
            }
        } else if platform["os"] != image["Os"]
            || platform["architecture"] != image["Architecture"]
            || (!image["Variant"].is_null() && platform["variant"] != image["Variant"])
        {
            continue;
        }
        let id = ["SchemaV2Manifest", "OCIManifest"]
            .iter()
            .find_map(|k| entry[k]["config"]["digest"].as_str())
            .ok_or(INVALID)?;
        if found.replace(digest(id)?).is_some() {
            return Err("平台存在多个匹配版本，无法判断".into());
        }
    }
    found.ok_or_else(|| "未找到匹配平台的镜像配置摘要".into())
}
pub(super) async fn check(e: &Engine, id: &str, o: &Options) -> Result<Value> {
    let c = inspect_container(e, id).await?;
    let image = reference(&c)?;
    if image != o.image
        || image.contains('@')
        || image.starts_with("sha256:")
        || check_id(image).is_ok()
    {
        return Err("镜像已变化或未使用可更新标签".into());
    }
    let local = string(&c, "Image")?;
    let metadata = inspect_image(e, local).await?;
    let out = e
        .run(&["manifest", "inspect", "--verbose", image], &[])
        .await
        .map_err(|_| "无法读取远程清单，请核对镜像名、CLI 支持和仓库访问权限")?;
    let data: Value = serde_json::from_slice(&out.out).map_err(|_| INVALID)?;
    let remote = remote_digest(&data, &metadata)?;
    Ok(json!({"local":local,"remote":remote,"changed":local!=remote}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn events_exclude_exec() {
        let id = "a".repeat(64);
        let rows =
            events(format!("1\t{id}\texec_create: hidden\tapp\n2\t{id}\tdie\tapp").as_bytes())
                .unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0][2], "die");
    }
    #[test]
    fn match_platform_only() {
        let id = format!("sha256:{}", "a".repeat(64));
        let image = json!({"Architecture":"arm64","Os":"linux"});
        let entry = json!({"Descriptor":{"platform":{"architecture":"arm64","os":"linux"}},"OCIManifest":{"config":{"digest":id}}});
        assert_eq!(remote_digest(&json!([entry]), &image).unwrap(), id);
        assert!(remote_digest(&json!([entry, entry]), &image).is_err());
    }
}
