//! 以编号 1 的实例为锚点。只扩缩无持久化、无端口声明的同版本服务。
use super::*;
const UNSAFE: &str = "仅支持无挂载、无端口声明与固定名称的无状态服务。请选择运行中的 1 号副本";
const CHECK: &str = "副本数或状态未确认，可能部分完成。请刷新核对，勿重复提交";

async fn members(e: &Engine, o: &Options) -> Result<Vec<String>> {
    let rows = e
        .run(
            &[
                "ps",
                "-aq",
                "--no-trunc",
                "--filter",
                &format!("label={PROJECT}={}", o.project),
                "--filter",
                &format!("label={SERVICE}={}", o.service),
            ],
            &[],
        )
        .await?;
    let mut ids = std::str::from_utf8(&rows.out)
        .map_err(|_| INVALID)?
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if !(1..=10).contains(&ids.len()) {
        return Err(UNSAFE.into());
    }
    for id in &ids {
        check_id(id)?
    }
    ids.sort();
    Ok(ids)
}
fn guard(s: &Value) -> Result<()> {
    if ["container_name", "volumes", "ports", "scale", "mac_address"]
        .iter()
        .any(|k| !s[*k].is_null())
        || !s["deploy"]["replicas"].is_null()
        || s["network_mode"] == "host"
        || s["networks"].as_object().is_some_and(|nets| {
            nets.values()
                .any(|n| !n["ipv4_address"].is_null() || !n["ipv6_address"].is_null())
        })
    {
        return Err(UNSAFE.into());
    }
    Ok(())
}
fn check_instance(v: &Value, old: &Value) -> Result<()> {
    if state(v)? != "running"
        || !v["Mounts"].as_array().is_some_and(Vec::is_empty)
        || v["Image"] != old["Image"]
        || !string(labels(v), "com.docker.compose.oneoff")?.eq_ignore_ascii_case("false")
    {
        return Err(UNSAFE.into());
    }
    Ok(())
}
pub(super) async fn run(e: &Engine, o: &Options, old: &Value, apply: bool) -> Result<Value> {
    validate(old, o)?;
    if !(1..=10).contains(&o.replicas) || o.path == "-" || !o.text.is_empty() {
        return Err(UNSAFE.into());
    }
    check_instance(old, old)?;
    let ids = members(e, o).await?;
    if !ids.iter().any(|s| old["Id"] == *s) || ids.len() == o.replicas as usize {
        return Err("请核对服务及目标副本数，当前未变更".into());
    }
    let mut base = model::load(e, o, old).await?;
    guard(&base["services"][&o.service])?;
    let mut snapshots = vec![];
    for id in &ids {
        let v = inspect_container(e, id).await?;
        check_instance(&v, old)?;
        // 同一项目标签可能来源于多个目录。拒绝把不属于已核对配置的实例一起缩容。
        let l = labels(&v);
        let path = if l[FILES] == "-" {
            &l[SOURCE]
        } else {
            &l[FILES]
        };
        if l[DIRECTORY] != o.directory
            || path != &o.path
            || environment_source(l)? != o.env_files
            || !model::matches(e, o, &v, &base).await?
        {
            return Err(CHANGED.into());
        }
        snapshots.push(snapshot(&v));
    }
    model::bind_existing(&mut base, o, old)?;
    let mut now = describe(old)?;
    now["image"] = target(old)?["reference"].clone();
    let version = model::version(e, o, &base, &now, &Value::Null).await?;
    let rev = fingerprint(json!([snapshots, base, o.replicas]));
    if !apply {
        return Ok(json!({"revision":rev,"ids":ids,"replicas":o.replicas}));
    }
    if o.revision != rev || o.ids != ids || members(e, o).await? != ids {
        return Err(STALE.into());
    }
    let count = format!("{}={}", o.service, o.replicas);
    model::compose(
        e,
        o,
        &["-"],
        &[],
        &version.body,
        &[
            "up",
            "-d",
            "--no-deps",
            "--no-build",
            "--pull",
            "never",
            "--no-recreate",
            "--remove-orphans=false",
            "--scale",
            &count,
            &o.service,
        ],
    )
    .await
    .map_err(|_| CHECK)?;
    let after = members(e, o).await.map_err(|_| CHECK)?;
    if after.len() != o.replicas as usize || !after.iter().any(|s| old["Id"] == *s) {
        return Err(CHECK.into());
    }
    for id in &after {
        let c = inspect_container(e, id).await.map_err(|_| CHECK)?;
        check_instance(&c, old).map_err(|_| CHECK)?;
    }
    Ok(json!({"ok":true}))
}

#[test]
fn refuses_stateful() {
    for s in [
        json!({"volumes":[{}]}),
        json!({"ports":[{}]}),
        json!({"container_name":"fixed"}),
        json!({"network_mode":"host"}),
    ] {
        assert!(guard(&s).is_err())
    }
}
#[tokio::test]
#[ignore]
async fn docker_fixture_scale() {
    assert_eq!(
        std::env::var("OPSHUB_DOCKER_TEST").as_deref(),
        Ok("isolated")
    );
    let e = Engine::Local;
    let project = format!("dev-scale-{}", uuid::Uuid::new_v4());
    let dir = std::env::temp_dir().join(&project);
    std::fs::create_dir(&dir).unwrap();
    let file = dir.canonicalize().unwrap().join("compose.yaml");
    std::fs::write(&file,"services:\n  worker:\n    image: python:3.12-alpine\n    network_mode: none\n    command: [sleep, '180']\n    stop_grace_period: 1s\n").unwrap();
    let path = file.to_str().unwrap();
    let cycle = async {
        e.run(
            &[
                "compose", "-p", &project, "-f", path, "up", "-d", "--pull", "never",
            ],
            &[],
        )
        .await?;
        let mut o = Options {
            project: project.clone(),
            service: "worker".into(),
            path: path.into(),
            directory: file.parent().unwrap().to_str().unwrap().into(),
            ..Default::default()
        };
        let id = member(&e, &o).await?;
        let old = inspect_container(&e, &id).await?;
        o.name = cname(&old)?.into();
        for replicas in [2, 1] {
            o.replicas = replicas;
            let p = run(&e, &o, &old, false).await?;
            o.ids = serde_json::from_value(p["ids"].clone()).unwrap();
            assert!(run(&e, &o, &old, true).await.is_err());
            o.revision = string(&p, "revision")?.to_string();
            run(&e, &o, &old, true).await?;
        }
        Ok::<(), String>(())
    }
    .await;
    e.run(&["compose", "-p", &project, "-f", path, "down"], &[])
        .await
        .unwrap();
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
    cycle.unwrap()
}
