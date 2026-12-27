// 编辑仅接收受限差异。完整容器配置和未改动的变量值留在适配层。
use super::*;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Patch {
    base: String,
    cpu_milli: Option<u64>,
    memory_mib: Option<u64>,
    restart: String,
    ports: Vec<(String, u16, u16, String)>,
    variables: BTreeMap<String, String>,
    read_only: BTreeMap<String, bool>,
}
fn form(c: &Value) -> Result<Value> {
    let mut list = vec![];
    if let Some(map) = c["HostConfig"]["PortBindings"].as_object() {
        for (port, addrs) in map {
            let (n, proto) = port.split_once('/').ok_or(INVALID)?;
            for addr in addrs.as_array().ok_or(INVALID)? {
                list.push(json!([
                    string(addr, "HostIp")?,
                    string(addr, "HostPort")?
                        .parse::<u16>()
                        .map_err(|_| INVALID)?,
                    n.parse::<u16>().map_err(|_| INVALID)?,
                    proto
                ]));
            }
        }
    }
    let mounts = c["Mounts"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|v| json!({"path":v["Destination"],"kind":v["Type"],"readonly":v["RW"]==false}))
        .collect::<Vec<_>>();
    let keys = env(&c["Config"])?.into_keys().collect::<Vec<_>>();
    Ok(
        json!({"nano":c["HostConfig"]["NanoCpus"],"memory":c["HostConfig"]["Memory"],"base":fingerprint(snapshot(c)),"ports":list,"restart":restart(c)?,"mounts":mounts,"keys":keys}),
    )
}
fn mount(c: &mut Value, dst: &str, readonly: bool) -> Result<()> {
    let m = c["Mounts"]
        .as_array_mut()
        .ok_or(INVALID)?
        .iter_mut()
        .find(|m| m["Destination"] == dst)
        .ok_or(INVALID)?;
    if m["Type"] != "volume" && !(m["Type"] == "bind" && readonly) {
        return Err("仅可切换命名卷读写或将已有绑定改为只读".into());
    }
    let src = string(
        m,
        if m["Type"] == "volume" {
            "Name"
        } else {
            "Source"
        },
    )?
    .to_string();
    let mode = if readonly { "ro" } else { "rw" };
    if !matches!(m["Mode"].as_str(), Some("ro" | "rw" | "")) {
        return Err("不支持改动带扩展参数的挂载".into());
    }
    m["RW"] = json!(!readonly);
    let h = &mut c["HostConfig"];
    if let Some(spec) = h["Mounts"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|v| v["Target"] == dst && v["Source"] == src)
    {
        spec["ReadOnly"] = json!(readonly);
        if !readonly {
            spec.as_object_mut().ok_or(INVALID)?.remove("ReadOnly");
        }
    } else {
        let pair = format!("{src}:{dst}");
        let entry = h["Binds"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .find(|v| {
                v.as_str().is_some_and(|s| {
                    s == pair
                        || s.strip_prefix(&pair)
                            .is_some_and(|m| matches!(m, ":ro" | ":rw"))
                })
            })
            .ok_or(INVALID)?;
        *entry = json!(format!("{pair}:{mode}"));
    }
    Ok(())
}
fn desired(c: &Value, p: &Patch) -> Result<Value> {
    if p.base != fingerprint(snapshot(c)) {
        return Err(STALE.into());
    }
    let mut v = c.clone();
    // 只在明确变更时写入，避免按界面单位舍入已有非整数限制。
    let h = &mut v["HostConfig"];
    if let Some(cpu) = p.cpu_milli {
        if cpu > 1024000
            || ["CpuPeriod", "CpuQuota"]
                .iter()
                .any(|k| h[k].as_i64().unwrap_or(0) != 0)
        {
            return Err("CPU 限制超出范围或与自定义周期冲突".into());
        }
        h["NanoCpus"] = json!(cpu * 1_000_000);
    }
    if let Some(mib) = p.memory_mib {
        if mib != 0 && !(6..=16777216).contains(&mib) {
            return Err("内存请填写 0 或至少 6 MiB".into());
        }
        let old = h["Memory"].as_u64().unwrap_or(0);
        let swap = h["MemorySwap"].as_i64().unwrap_or(0);
        let bytes = mib * 1048576;
        if h["MemoryReservation"].as_u64().unwrap_or(0) > bytes && bytes > 0 {
            return Err("内存上限低于已有预留量".into());
        }
        if swap > 0 && swap as u64 != old.saturating_mul(2) && swap as u64 != old {
            return Err("容器使用自定义交换空间限制，请单独核对".into());
        }
        h["Memory"] = json!(bytes);
        h["MemorySwap"] = json!(if bytes == 0 {
            0
        } else if swap < 0 {
            -1
        } else if old != 0 && swap as u64 == old {
            bytes as i64
        } else {
            (bytes * 2) as i64
        });
    }
    let (policy, max) = match p.restart.as_str() {
        k @ ("no" | "always" | "unless-stopped") => (k, 0),
        k if k.starts_with("on-failure:") => {
            ("on-failure", k[11..].parse::<u32>().map_err(|_| INVALID)?)
        }
        _ => return Err(INVALID.into()),
    };
    v["HostConfig"]["RestartPolicy"] = json!({"Name":policy,"MaximumRetryCount":max});
    let mut bindings = BTreeMap::<String, Vec<Value>>::new();
    for (ip, outer, inner, proto) in &p.ports {
        if *outer == 0
            || *inner == 0
            || !matches!(proto.as_str(), "tcp" | "udp")
            || (!ip.is_empty() && ip.parse::<std::net::IpAddr>().is_err())
        {
            return Err("端口或监听地址无效".into());
        }
        let name = format!("{inner}/{proto}");
        let entry = json!({"HostIp":ip,"HostPort":outer.to_string()});
        let values = bindings.entry(name.clone()).or_default();
        if values.contains(&entry) {
            return Err("端口重复".into());
        }
        values.push(entry);
        v["Config"]["ExposedPorts"][&name] = json!({});
    }
    if !bindings.is_empty() || !c["HostConfig"]["PortBindings"].is_null() {
        v["HostConfig"]["PortBindings"] = json!(bindings);
    }
    if !p.variables.is_empty() {
        let mut vars = env(&c["Config"])?;
        for (key, value) in &p.variables {
            if key.is_empty()
                || key.as_bytes()[0].is_ascii_digit()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || value.contains('\0')
            {
                return Err("变量名或值无效".into());
            }
            vars.insert(key.clone(), value.clone());
        }
        v["Config"]["Env"] = json!(vars
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>());
    }
    for (dst, ro) in &p.read_only {
        mount(&mut v, dst, *ro)?;
    }
    Ok(v)
}
pub(super) async fn run(
    e: &Engine,
    action: &str,
    id: &str,
    o: &Options,
    journal: Option<&Journal<'_>>,
) -> Result<Value> {
    let old = inspect(e, id).await?;
    if state(&old)? != "running" || cname(&old)?.len() > 110 {
        return Err("请选择运行中的独立容器，名称不超过 110 个字符".into());
    }
    networking(&old)?;
    let now = describe(&old)?;
    let image = reference(&old)?.to_owned();
    let data = inspect_image(e, string(&old, "Image")?).await?;
    bindings(&old, &data["Config"])?;
    if action == "configRead" {
        return form(&old);
    }
    let patch: Patch = serde_json::from_str(&o.text).map_err(|_| INVALID)?;
    let next = desired(&old, &patch)?;
    let cloning = matches!(action, "clonePreview" | "cloneApply");
    if cloning {
        resources::name(&o.service)?;
        if o.service == cname(&old)?
            || next["Mounts"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .any(|m| m["RW"] == true && m["Type"] != "tmpfs")
        {
            return Err("请改用新名称，克隆只允许共享只读挂载".into());
        }
        let old_ports = form(&old)?;
        for port in old_ports["ports"].as_array().ok_or(INVALID)? {
            if patch
                .ports
                .iter()
                .any(|(_, n, _, proto)| port[1] == *n && port[3] == *proto)
            {
                return Err("请更换源容器正在占用的主机端口".into());
            }
        }
    }
    if !cloning && next == old {
        return Err("配置没有变化".into());
    }
    let mut summary = json!({"current":now,"next":describe(&next)?,"rollback":false,"keys":patch.variables.keys().collect::<Vec<_>>(),"modes":patch.read_only});
    summary["next"]["id"] = Value::Null;
    if cloning {
        summary["next"]["name"] = json!(o.service);
    }
    let revision = fingerprint(json!([snapshot(&old), snapshot(&next), cloning, o.service]));
    if matches!(action, "configPreview" | "clonePreview") {
        summary["revision"] = json!(revision);
        return Ok(summary);
    }
    if o.name != cname(&old)? || o.revision != revision {
        return Err(STALE.into());
    }
    if cloning {
        // 不复制回滚链、网络别名和自定义主机名。副本留在 created 状态，启动须另行确认。
        let mut cfg = next["Config"].clone();
        cfg["Hostname"] = json!("");
        cfg["Image"] = next["Image"].clone();
        cfg["HostConfig"] = next["HostConfig"].clone();
        let mut network = networking(&next)?;
        if let Some(map) = network["EndpointsConfig"].as_object_mut() {
            for v in map.values_mut() {
                v["Aliases"] = json!([o.service]);
            }
        }
        cfg["NetworkingConfig"] = network;
        let mut tags = cfg["Labels"].as_object().cloned().unwrap_or_default();
        for key in [PREVIOUS, BACKUP, ORIGINAL, RESTART] {
            tags.remove(key);
        }
        tags.insert(REFERENCE.into(), json!(image));
        cfg["Labels"] = json!(tags);
        let new = create::candidate(e, &o.service, &cfg).await?;
        let clone = inspect(e, &new).await?;
        if state(&clone)? != "created"
            || cname(&clone)? != o.service
            || clone["Image"] != old["Image"]
            || clone["HostConfig"]["NanoCpus"] != cfg["HostConfig"]["NanoCpus"]
            || clone["HostConfig"]["Memory"] != cfg["HostConfig"]["Memory"]
            || env(&clone["Config"])? != env(&cfg)?
            || ports(&clone["HostConfig"])? != ports(&cfg["HostConfig"])?
            || clone["Mounts"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .any(|m| m["RW"] == true && m["Type"] != "tmpfs")
        {
            return Err("已创建副本但配置核对失败，请保持停止并检查".into());
        }
        return Ok(json!({"created":new}));
    }
    let record = journal.map(|j| j.begin(&summary)).transpose()?;
    let plan = Plan {
        current: old,
        desired: Some(next),
        summary,
        revision,
        image,
        previous: None,
    };
    recorded(record, switch::apply(e, plan)).await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_config_retains_unmodified_values_and_checks_revision() {
        let c = json!({"Id":"sample","Config":{"Env":["SECRET=do-not-return","VAR=old"]},"HostConfig":{"RestartPolicy":{"Name":"no","MaximumRetryCount":0},"Binds":["data:/data:rw"]},"Mounts":[{"Type":"volume","Name":"data","Destination":"/data","RW":true,"Mode":"rw"}]});
        let original = form(&c).unwrap();
        assert!(!original.to_string().contains("do-not-return"));
        let mut patch:Patch=serde_json::from_value(json!({"base":original["base"],"restart":"on-failure:3","ports":[["127.0.0.1",8181,80,"tcp"]],"variables":{"VAR":"new"},"readOnly":{"/data":true}})).unwrap();
        let v = desired(&c, &patch).unwrap();
        assert_eq!(env(&v["Config"]).unwrap()["SECRET"], "do-not-return");
        assert_eq!(env(&v["Config"]).unwrap()["VAR"], "new");
        assert_eq!(restart(&v).unwrap(), "on-failure:3");
        assert_eq!(
            ports(&v["HostConfig"]).unwrap(),
            ["127.0.0.1:8181 → 80/tcp"]
        );
        assert_eq!(v["HostConfig"]["Binds"][0], "data:/data:ro");
        assert!(desired(&v, &patch).is_err());
        patch.read_only.insert("/missing".into(), true);
        assert!(desired(&c, &patch).is_err());
        patch.ports[0].1 = 0;
        assert!(desired(&c, &patch).is_err());
    }
}
