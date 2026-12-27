use super::*;
const FAIL: &str = "仅支持未被运行容器使用、无额外挂载参数的本机驱动卷";
async fn check(e: &Engine, source: &str, restore: bool) -> Result<()> {
    let info = e
        .run(
            &["volume", "inspect", "--format", "{{json .}}", source],
            &[],
        )
        .await?;
    let v: Value = serde_json::from_slice(&info.out).map_err(|_| FAIL)?;
    if v["Driver"] != "local"
        || v["Name"] != source
        || !v["Options"].is_null() && !v["Options"].as_object().is_some_and(|o| o.is_empty())
    {
        return Err(FAIL.into());
    }
    if restore && v["Labels"]["opshub.kind"] != "backup" {
        return Err("请选择 OpsHub 创建的备份卷".into());
    }
    let usage = e
        .run(&["ps", "-q", "--filter", &format!("volume={source}")], &[])
        .await?;
    if !usage.out.is_empty() {
        return Err(FAIL.into());
    }
    Ok(())
}
pub(super) async fn copy(e: &Engine, restore: bool, o: &Options) -> Result<Value> {
    copy_with_image(e, restore, o, "busybox:1.36").await
}
async fn copy_with_image(e: &Engine, restore: bool, o: &Options, helper: &str) -> Result<Value> {
    let src = resources::name(&o.name)?;
    check(e, src, restore).await?;
    // 只运行本机预装的辅助镜像，不拉取，不开放网络，不挂载主机路径。
    let raw = e
        .run(&["image", "inspect", "--format", "{{.Id}}", helper], &[])
        .await
        .map_err(|_| "请在此引擎准备可信的 busybox:1.36 镜像")?;
    let image = std::str::from_utf8(&raw.out).map_err(|_| FAIL)?.trim();
    check_id(image.strip_prefix("sha256:").ok_or(FAIL)?)?;
    let kind = if restore { "restore" } else { "backup" };
    let marker = uuid::Uuid::new_v4().to_string();
    let dst = format!("opshub-{kind}-{marker}");
    let tag = format!("opshub.kind={kind}");
    let nonce = uuid::Uuid::new_v4().to_string();
    let label = format!("opshub.job={nonce}");
    e.run(
        &[
            "volume", "create", "--driver", "local", "--label", &tag, "--label", &label, &dst,
        ],
        &[],
    )
    .await?;
    let check_new = e
        .run(
            &[
                "volume",
                "inspect",
                "--format",
                r#"{{index .Labels "opshub.job"}}"#,
                &dst,
            ],
            &[],
        )
        .await?;
    if check_new.out.trim_ascii() != nonce.as_bytes() {
        return Err("卷归属变化，已中止".into());
    }
    check(e, src, restore).await?;
    let input = format!("type=volume,src={src},dst=/source,readonly,volume-nocopy");
    let output = format!("type=volume,src={dst},dst=/target,volume-nocopy");
    // 复制中断保留现场。仅成功产生校验标记的备份可作为恢复源。
    // 不跟随软链接，也不让 diff 在命名管道、设备文件上阻塞。
    let verify_source =
        r#"set -eu; unexpected=$(find /source ! -type d ! -type f -print); test -z "$unexpected""#;
    let operation = if restore {
        r#"test -f /source/.opshub-complete; test -d /source/data; test -z "$(ls -A /target)"; cp -a /source/data/. /target/; diff -qr /source/data /target"#
    } else {
        r#"test -z "$(ls -A /target)"; mkdir /target/data; cp -a /source/. /target/data/; diff -qr /source /target/data; touch /target/.opshub-complete"#
    };
    let script = format!("{verify_source}; {operation}");
    e.pipe(
        &[
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--security-opt=no-new-privileges",
            "--mount",
            &input,
            "--mount",
            &output,
            "--entrypoint",
            "/bin/sh",
            image,
            "-c",
            &script,
        ],
        &[][..],
        &mut tokio::io::sink(),
        65536,
        1800,
    )
    .await
    .map_err(|_| format!("复制未确认，保留新卷 {dst}，请核对空间、权限和文件类型"))?;
    Ok(json!({"backup":dst}))
}

// 只接受普通文件和目录，不在宿主机解包。使用私有临时文件，在校验后再创建目标卷。
fn verify_tar(file: std::fs::File) -> Result<std::fs::File> {
    use std::io::Seek;
    let size = file.metadata().map_err(|_| "无法读取归档")?.len();
    if size < 1024 || size % 512 != 0 {
        return Err("TAR 长度不完整".into());
    }
    let mut archive = tar::Archive::new(file);
    let invalid = "仅支持不含链接、设备或上级路径的普通 TAR";
    for entry in archive.entries().map_err(|_| invalid)? {
        let item = entry.map_err(|_| invalid)?;
        let ty = item.header().entry_type();
        if item
            .raw_file_position()
            .saturating_add(item.size())
            .saturating_add(1024)
            > size
            || !(ty.is_file() || ty.is_dir())
            || item.path().map_err(|_| invalid)?.components().any(|p| {
                !matches!(
                    p,
                    std::path::Component::CurDir | std::path::Component::Normal(_)
                )
            })
        {
            return Err(invalid.into());
        }
    }
    let mut f = archive.into_inner();
    f.rewind().map_err(|_| invalid)?;
    Ok(f)
}
pub(super) async fn portable(
    e: &Engine,
    dest: Option<&Engine>,
    action: &str,
    o: &Options,
) -> Result<Value> {
    portable_with_image(e, dest, action, o, "busybox:1.36").await
}

async fn portable_with_image(
    e: &Engine,
    dest: Option<&Engine>,
    action: &str,
    o: &Options,
    helper: &str,
) -> Result<Value> {
    use tokio::io::{AsyncSeekExt, AsyncWriteExt};
    const LIMIT: u64 = 8 * 1024 * 1024 * 1024;
    let io = "请检查本机文件或可用空间（上限 8 GiB）";
    let mut file = tokio::fs::File::from_std(tempfile::tempfile().map_err(|_| io)?);
    let base = [
        "run",
        "--rm",
        "-i",
        "--pull=never",
        "--network=none",
        "--read-only",
        "--security-opt=no-new-privileges",
        "--mount",
    ];
    if action == "volumeImport" {
        let Some(path) = rfd::AsyncFileDialog::new()
            .add_filter("TAR", &["tar"])
            .pick_file()
            .await
        else {
            return Ok(json!({"cancelled":true}));
        };
        let mut input = tokio::fs::File::open(path.path()).await.map_err(|_| io)?;
        let meta = input.metadata().await.map_err(|_| io)?;
        if !meta.is_file() || meta.len() > LIMIT || meta.len() < 1024 {
            return Err(io.into());
        }
        use tokio::io::AsyncReadExt;
        if tokio::io::copy(&mut (&mut input).take(LIMIT + 1), &mut file)
            .await
            .map_err(|_| io)?
            != meta.len()
        {
            return Err("归档在读取时已变化".into());
        }
    } else {
        check(e, &o.name, false).await?;
        let mount = format!(
            "type=volume,source={},target=/source,readonly,volume-nocopy",
            o.name
        );
        let mut args = base.to_vec();
        args.extend([
            mount.as_str(),
            "--entrypoint",
            "/bin/tar",
            helper,
            "-cf",
            "-",
            "-C",
            "/source",
            ".",
        ]);
        e.pipe(&args, &[][..], &mut file, LIMIT, 1800).await?;
        check(e, &o.name, false).await?;
    }
    file.flush().await.map_err(|_| io)?;
    file.rewind().await.map_err(|_| io)?;
    let raw = file.into_std().await;
    let verified = tokio::task::spawn_blocking(move || verify_tar(raw))
        .await
        .map_err(|_| io)??;
    let mut file = tokio::fs::File::from_std(verified);
    if action == "volumeExport" {
        let Some(path) = rfd::AsyncFileDialog::new()
            .set_file_name(format!("{}.tar", o.name))
            .save_file()
            .await
        else {
            return Ok(json!({"cancelled":true}));
        };
        let output =
            tempfile::NamedTempFile::new_in(path.path().parent().ok_or(io)?).map_err(|_| io)?;
        let mut writer = tokio::fs::File::from_std(output.reopen().map_err(|_| io)?);
        tokio::io::copy(&mut file, &mut writer)
            .await
            .map_err(|_| io)?;
        writer.sync_all().await.map_err(|_| io)?;
        drop(writer);
        output
            .persist_noclobber(path.path())
            .map_err(|_| "目标已存在或无法保存")?;
        return Ok(json!({}));
    }
    let d = dest.unwrap_or(e);
    d.run(&["image", "inspect", helper, "--format", "{{.Id}}"], &[])
        .await?;
    let name = format!("opshub-import-{}", uuid::Uuid::new_v4());
    let nonce = uuid::Uuid::new_v4().to_string();
    d.run(
        &[
            "volume",
            "create",
            "--driver",
            "local",
            "--label",
            &format!("opshub.job={nonce}"),
            &name,
        ],
        &[],
    )
    .await?;
    let label = d
        .run(
            &[
                "volume",
                "inspect",
                "--format",
                r#"{{index .Labels "opshub.job"}}"#,
                &name,
            ],
            &[],
        )
        .await?;
    if label.out.trim_ascii() != nonce.as_bytes() {
        return Err("新卷标识变化".into());
    }
    check(d, &name, false).await?;
    let mount = format!("type=volume,source={name},target=/target,volume-nocopy");
    let mut args = base.to_vec();
    args.extend([
        mount.as_str(),
        "--entrypoint",
        "/bin/sh",
        helper,
        "-ec",
        r#"test -z "$(ls -A /target)" && tar -xf - -C /target"#,
    ]);
    d.pipe(&args, file, tokio::io::sink(), 65536, 1800)
        .await
        .map_err(|_| format!("恢复未确认，请核对保留的新卷 {name}"))?;
    Ok(json!({"backup":name}))
}

#[test]
fn archive_rejects_links() {
    use std::io::Seek;
    for (kind, ok) in [
        (tar::EntryType::Regular, true),
        (tar::EntryType::Symlink, false),
        (tar::EntryType::Fifo, false),
    ] {
        let mut builder = tar::Builder::new(tempfile::tempfile().unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o600);
        header.set_entry_type(kind);
        builder
            .append_data(&mut header, "entry", std::io::empty())
            .unwrap();
        let mut data = builder.into_inner().unwrap();
        data.rewind().unwrap();
        assert_eq!(verify_tar(data).is_ok(), ok);
    }
}
#[tokio::test]
#[ignore = "仅在本机隔离卷中运行，使用已缓存 Alpine 镜像的 BusyBox"]
async fn isolated_volume_roundtrip() {
    let e = Engine::Local;
    let nonce = uuid::Uuid::new_v4().to_string();
    let src = format!("dev-opshub-{nonce}");
    let image = "postgres:16-alpine";
    let tag = format!("opshub.fixture={nonce}");
    e.run(&["volume", "create", "--label", &tag, &src], &[])
        .await
        .unwrap();
    let mut created = vec![src.clone()];
    let result: Result<()> = async {
        let mount = format!("type=volume,src={src},dst=/work,volume-nocopy");
        let args = [
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--mount",
            &mount,
            "--entrypoint",
            "/bin/sh",
            image,
            "-c",
            "mkdir /work/dir && echo demo > /work/dir/.sample",
        ];
        e.run(&args, &[]).await?;
        let mut name = src.clone();
        for restore in [false, true] {
            let reply = copy_with_image(
                &e,
                restore,
                &Options {
                    name,
                    ..Default::default()
                },
                image,
            )
            .await?;
            name = reply["backup"].as_str().ok_or(FAIL)?.to_owned();
            created.push(name.clone());
        }
        // 同一隔离引擎模拟接收端，走完整 TAR 导出、校验和新卷恢复流程。
        let sent = portable_with_image(
            &e,
            Some(&e),
            "volumeSend",
            &Options {
                name,
                ..Default::default()
            },
            image,
        )
        .await?;
        let name = sent["backup"].as_str().ok_or(FAIL)?;
        created.push(name.to_owned());
        let contents = e
            .run(
                &[
                    "run",
                    "--rm",
                    "--pull=never",
                    "--network=none",
                    "--read-only",
                    "--mount",
                    &format!("type=volume,src={name},dst=/work,volume-nocopy,readonly"),
                    "--entrypoint",
                    "/bin/sh",
                    image,
                    "-c",
                    "cat /work/dir/.sample",
                ],
                &[],
            )
            .await?;
        if contents.out != b"demo\n" {
            return Err(FAIL.into());
        }
        Ok(())
    }
    .await;
    for n in &created {
        e.run(&["volume", "rm", n], &[]).await.unwrap();
    }
    result.unwrap();
}
