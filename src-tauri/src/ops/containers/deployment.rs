// Compose 自己解析配置，WebView 只收到服务摘要。复核后只向 up 传选中的服务名。
use super::{json, resources, storage, Engine, Options, Result, Value};
const INVALID: &str = "无法解析 Compose 服务，请检查可信配置、环境及 Compose v2 版本";

fn summary(model: &Value) -> Result<Vec<Value>> {
    let services = model["services"]
        .as_object()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or(INVALID)?;
    services
        .iter()
        .map(|(key, service)| service_row(key, service))
        .collect()
}
fn service_row(key: &str, v: &Value) -> Result<Value> {
    resources::name(key)?;
    let image = v["image"].as_str().and_then(|i| resources::image(i).ok());
    let deps = v["depends_on"]
        .as_object()
        .map(|d| d.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let ports = v["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let target = p["target"].as_u64()?;
            let published = p["published"].as_str().unwrap_or("动态");
            Some(format!("{published} → {target}"))
        })
        .collect::<Vec<_>>();
    let allowed = image.is_some()
        && v["privileged"] != true
        && [
            "build",
            "post_start",
            "pre_stop",
            "devices",
            "provider",
            "use_api_socket",
        ]
        .iter()
        .all(|k| v[k].is_null());
    Ok(json!({
        "name":key,"image":image,"deps":deps,"ports":ports,
        "mounts":v["volumes"].as_array().map_or(0,Vec::len),"allowed":allowed
    }))
}
pub(super) fn selection(o: &Options) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    if o.services.is_empty()
        || o.services.len() > 32
        || o.services
            .iter()
            .any(|s| resources::name(s).is_err() || !seen.insert(s))
    {
        return Err("请选择 1 到 32 个不同服务".into());
    }
    Ok(())
}
pub(super) async fn execute(e: &Engine, o: &Options, apply: bool) -> Result<Value> {
    let project = resources::name(&o.name)?;
    if o.text.trim().is_empty() {
        return Err(INVALID.into());
    }
    let base = ["compose", "-p", project, "-f", "-"];
    let mut config = base.to_vec();
    config.extend(["config", "--format", "json"]);
    let raw = e
        .run(&config, o.text.as_bytes())
        .await
        .map_err(|_| INVALID)?;
    let model: Value = serde_json::from_slice(&raw.out).map_err(|_| INVALID)?;
    let services = summary(&model)?;
    let bytes = serde_json::to_vec(&model).map_err(|_| INVALID)?;
    let revision = storage::revision(&bytes);
    if !apply {
        return Ok(json!({"services":services,"revision":revision}));
    }
    selection(o)?;
    if revision != o.revision
        || o.services.iter().any(|n| {
            !services
                .iter()
                .any(|r| r["name"] == n.as_str() && r["allowed"] == true)
        })
    {
        return Err("配置已变化或服务不支持部署，请重新解析并选择".into());
    }
    // 快照重新输入时若环境插值、默认值等发生漂移，停止部署。
    let replay = e.run(&config, &bytes).await.map_err(|_| INVALID)?;
    if serde_json::from_slice::<Value>(&replay.out).map_err(|_| INVALID)? != model {
        return Err("Compose 快照无法无损还原，已停止部署".into());
    }
    let mut args = base.to_vec();
    args.extend([
        "up",
        "-d",
        "--no-build",
        "--no-deps",
        "--remove-orphans=false",
    ]);
    args.extend(o.services.iter().map(String::as_str));
    e.run(&args, &bytes)
        .await
        .map_err(|_| "部署未全部完成，请刷新检查服务状态，勿重复提交")?;
    Ok(json!({"ok":true}))
}

#[test]
fn summary_is_minimal_and_selection_is_explicit() {
    let model = json!({"services":{"db":{"image":"example:1","environment":{"PASS":"private-fixture"}},"worker":{"image":"example","privileged":true}}});
    let rows = summary(&model).unwrap();
    assert!(!json!(rows).to_string().contains("private-fixture"));
    assert!(rows
        .iter()
        .any(|s| s["name"] == "worker" && s["allowed"] == false));
    for items in [vec![], vec!["db", "db"], vec!["--build"]] {
        assert!(selection(&Options {
            services: items.into_iter().map(String::from).collect(),
            ..Default::default()
        })
        .is_err())
    }
}
