use super::*;
const INVALID: &str = "镜像或容器信息已变化，请重新选择";
pub(super) fn digest(id: &str) -> Result<&str> {
    let hex = id.strip_prefix("sha256:").ok_or(INVALID)?;
    check_id(hex)?;
    Ok(id)
}
pub(super) async fn view(e: &Engine, action: &str, id: &str, o: &Options) -> Result<Value> {
    if action == "layers" {
        let revision = digest(&o.revision)?;
        let out = e
            .run(
                &[
                    "image",
                    "history",
                    "--no-trunc",
                    "--format",
                    r"{{.ID}}\t{{.Size}}\t{{.CreatedAt}}",
                    revision,
                ],
                &[],
            )
            .await?;
        let text = String::from_utf8_lossy(&out.out);
        let rows: Vec<_> = text
            .lines()
            .map(|l| l.split('\t').collect::<Vec<_>>())
            .collect();
        return Ok(json!({"rows":rows}));
    }
    check_id(id)?;
    if action == "fileChanges" {
        let out = e.run(&["diff", id], &[]).await?;
        let text = String::from_utf8_lossy(&out.out);
        let rows: Vec<_> = text
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter_map(|(k, p)| {
                if !p.starts_with('/') {
                    return None;
                }
                Some([
                    match k {
                        "A" => "新增",
                        "C" => "修改",
                        "D" => "删除",
                        _ => return None,
                    },
                    p,
                ])
            })
            .collect();
        return Ok(json!({"rows":rows}));
    }
    let out = e
        .run(
            &[
                "container",
                "inspect",
                "--format",
                r#"{{if index .State "Health"}}{{json .State.Health.Log}}{{else}}null{{end}}"#,
                id,
            ],
            &[],
        )
        .await?;
    health_rows(&out.out)
}
fn health_rows(raw: &[u8]) -> Result<Value> {
    let v: Value = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    if !v.is_array() && !v.is_null() {
        return Err(INVALID.into());
    }
    let rows: Vec<_> = v
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .map(|item| {
            let output = item["Output"].as_str().unwrap_or_default();
            // 只允许明确的状态短语，探针输出可能包含响应正文、令牌和连接串。
            let summary = if output.trim().is_empty() {
                ""
            } else {
                let lower = output.to_lowercase();
                [
                    "connection refused",
                    "connection reset",
                    "no route to host",
                    "timed out",
                    "timeout",
                    "unhealthy",
                    "healthy",
                    "not found",
                    "unauthorized",
                    "forbidden",
                    "permission denied",
                    "pong",
                ]
                .into_iter()
                .find(|s| lower.contains(s))
                .unwrap_or("输出已隐藏")
            };
            json!([
                item["Start"],
                item["End"],
                item["ExitCode"].to_string(),
                summary
            ])
        })
        .collect();
    Ok(json!({"rows":rows}))
}
#[test]
fn probes_return_only_known_status_terms() {
    let r=health_rows(br#"[{"Output":"private response","ExitCode":1},{"Output":"connection refused on example.invalid","ExitCode":2}]"#).unwrap();
    assert_eq!(r["rows"][0][3], "connection refused");
    assert_eq!(r["rows"][1][3], "输出已隐藏");
    assert!(!r.to_string().contains("example.invalid"));
    assert_eq!(health_rows(b"null").unwrap()["rows"], json!([]));
    assert!(health_rows(b"{}").is_err());
}
async fn resolve(e: &Engine, image: &str) -> Result<String> {
    let out = e
        .run(
            &[
                "image",
                "inspect",
                "--format",
                "{{.Id}}",
                resources::image(image)?,
            ],
            &[],
        )
        .await?;
    Ok(digest(String::from_utf8_lossy(&out.out).trim())?.to_owned())
}
async fn check_tag(dest: &Engine, image: &str, revision: &str) -> Result<()> {
    if image == revision {
        return Ok(());
    }
    if !image.rsplit('/').next().is_some_and(|v| v.contains(':')) || image.contains('@') {
        return Err("请使用带版本标签的镜像".into());
    }
    let filter = format!("reference={image}");
    let out = dest
        .run(
            &[
                "image",
                "ls",
                "--no-trunc",
                "--filter",
                &filter,
                "--format",
                "{{.ID}}",
            ],
            &[],
        )
        .await?;
    if !out.out.is_empty() && String::from_utf8_lossy(&out.out).trim() != revision {
        return Err("目标已有其他版本的同名标签，已停止。请核对目标镜像列表".into());
    }
    Ok(())
}
// 以不可变镜像 ID 保存，流式中转，不借用用户仓库凭据，不落地 tar 文件。
pub(super) async fn relay(source: &Engine, dest: &Engine, o: &Options) -> Result<Value> {
    let revision = digest(&o.revision)?;
    let image = resources::image(&o.image)?;
    if resolve(source, image).await? != revision {
        return Err(INVALID.into());
    }
    check_tag(dest, image, revision).await?;
    let (writer, reader) = tokio::io::duplex(256 * 1024);
    let save_args = ["image", "save", revision];
    let send = source.pipe(&save_args, tokio::io::empty(), writer, 16u64 << 30, 1800);
    let load = dest.pipe(
        &["image", "load", "--quiet"],
        reader,
        tokio::io::sink(),
        2097152,
        1800,
    );
    tokio::try_join!(send, load)?;
    if resolve(dest, revision).await? != revision {
        return Err(INVALID.into());
    }
    if image != revision {
        check_tag(dest, image, revision).await?;
        dest.run(&["image", "tag", revision, image], &[]).await?;
        if resolve(dest, image).await? != revision {
            return Err(INVALID.into());
        }
    }
    Ok(json!({"revision":revision}))
}

#[tokio::test]
#[ignore = "使用两个独立回环 SSH 通道，命令由测试替身应答"]
async fn ssh_fixture_image_relay() {
    let (a, secret, _) = super::super::managed::tests::fixture();
    let (c1, _) = super::super::managed::connect(a.clone(), secret.clone())
        .await
        .unwrap();
    let (c2, _) = super::super::managed::connect(a, secret).await.unwrap();
    let src = Engine::Managed(std::sync::Arc::new(c1));
    let dst = Engine::Managed(std::sync::Arc::new(c2));
    let mut o = Options {
        image: "sample:1".into(),
        revision: format!("sha256:{}", "a".repeat(64)),
        ..Default::default()
    };
    assert_eq!(relay(&src, &dst, &o).await.unwrap()["revision"], o.revision);
    o.revision = format!("sha256:{}", "b".repeat(64));
    assert!(relay(&src, &dst, &o).await.is_err());
}
