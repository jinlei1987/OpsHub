// 仅操作同一引擎上的用户自定义 bridge。按 ID 复核网络与容器，禁止自动强制断开。
use super::*;
pub(in crate::ops::containers) fn validate(o: &Options, id: &str) -> Result<&'static str> {
    resources::name(&o.name)?;
    if matches!(o.name.as_str(), "none" | "host" | "bridge" | "default") {
        return Err("不操作内置网络".into());
    }
    if o.service == "create" && id.is_empty() && o.project.is_empty() {
        return Ok("创建本地 bridge 网络");
    }
    check_id(id)?;
    resources::name(&o.project)?;
    match o.service.as_str() {
        "join" => Ok("加入网络"),
        "leave" => Ok("退出网络"),
        _ => Err(INVALID.into()),
    }
}
async fn network(e: &Engine, name: &str) -> Result<Value> {
    const FIELDS: &str = concat!(
        r#"{"id":{{json .Id}},"name":{{json .Name}},"scope":{{json .Scope}},"#,
        r#""driver":{{json .Driver}},"labels":{{json .Labels}},"ingress":{{json .Ingress}}}"#,
    );
    let out = e
        .run(&["network", "inspect", "--format", FIELDS, name], &[])
        .await?;
    let n: Value = serde_json::from_slice(&out.out).map_err(|_| INVALID)?;
    check_id(string(&n, "id")?)?;
    if n["name"] != name
        || n["driver"] != "bridge"
        || n["scope"] != "local"
        || n["ingress"] == true
        || !n["labels"]["com.docker.compose.project"].is_null()
    {
        return Err("仅支持非 Compose 的自定义本地 bridge 网络".into());
    }
    Ok(n)
}
fn membership(c: &Value, o: &Options, n: &Value) -> Result<bool> {
    if cname(c)? != o.project
        || state(c)? != "running"
        || matches!(string(&c["HostConfig"], "NetworkMode")?, "host" | "none")
        || string(&c["HostConfig"], "NetworkMode")?.starts_with("container:")
    {
        return Err("容器状态或网络模式不支持".into());
    }
    let networks = c["Networks"].as_object().ok_or(INVALID)?;
    let Some(entry) = networks.get(&o.name) else {
        return Ok(false);
    };
    // Docker 在动态加入网络时也可能返回空的 IPAMConfig 对象。
    let ipam = &entry["IPAMConfig"];
    if entry["NetworkID"] != n["id"]
        || !(ipam.is_null()
            || ipam.as_object().is_some_and(|map| {
                map.values()
                    .all(|v| v.is_null() || v == "" || v == &json!([]))
            }))
    {
        return Err("网络 ID 变化或设置了静态地址".into());
    }
    Ok(true)
}
pub(in crate::ops::containers) async fn run(
    e: &Engine,
    action: &str,
    id: &str,
    o: &Options,
) -> Result<Value> {
    let label = validate(o, id)?;
    let create = o.service == "create";
    let join = o.service == "join";
    let (network_id, revision, info) = if create {
        let out = e
            .run(&["network", "ls", "--format", "{{.Name}}"], &[])
            .await?;
        if String::from_utf8_lossy(&out.out)
            .lines()
            .any(|s| s == o.name)
        {
            return Err("网络已存在".into());
        }
        (
            String::new(),
            fingerprint(json!([label, o.name])),
            format!("{label} · {}，子网由引擎分配", o.name),
        )
    } else {
        let n = network(e, &o.name).await?;
        let c = inspect(e, id).await?;
        if membership(&c, o, &n)? == join {
            return Err("容器网络关系已变化，请刷新核对".into());
        }
        let names = c["Networks"]
            .as_object()
            .ok_or(INVALID)?
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        let key = string(&n, "id")?;
        let message=format!(
            "{label} · {} → {} ({})\n当前网络 {}。可能改变访问范围、默认路由或中断连接。退出后原 IP 和别名可能无法恢复。",
            o.project, o.name, &key[..12], names
        );
        (
            key.to_owned(),
            fingerprint(json!([label, &n, snapshot(&c)])),
            message,
        )
    };
    if action == "networkPlan" {
        return Ok(json!({"revision":revision,"text":info}));
    }
    if o.revision != revision {
        return Err(STALE.into());
    }
    if create {
        let out = e
            .run(&["network", "create", "--driver", "bridge", &o.name], &[])
            .await?;
        let n = network(e, &o.name).await?;
        if string(&n, "id")? != String::from_utf8_lossy(&out.out).trim() {
            return Err(STALE.into());
        }
    } else {
        e.run(
            &[
                "network",
                if join { "connect" } else { "disconnect" },
                &network_id,
                id,
            ],
            &[],
        )
        .await?;
        if membership(&inspect(e, id).await?, o, &network(e, &o.name).await?)? != join {
            return Err("变更结果待核实，请刷新网络".into());
        }
    }
    Ok(json!({"done":true}))
}
