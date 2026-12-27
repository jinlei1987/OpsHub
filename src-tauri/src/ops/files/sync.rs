use super::*;
use std::collections::BTreeMap;
const CHANGED: &str = "目录或内容发生变化，请重新对比";
fn skip(name: &str, patterns: &[String]) -> bool {
    !filename(name)
        || name == ".opshub-trash"
        || name.contains(".opshub-")
        || patterns.iter().any(|p| {
            p.strip_prefix('*')
                .map_or(p == name, |suffix| name.ends_with(suffix))
        })
}
fn digest(data: &[u8]) -> String {
    format!("{:?}", ring::digest::digest(&ring::digest::SHA256, data))
}
async fn local_bytes(path: &Path) -> Result<Vec<u8>> {
    if !fs::symlink_metadata(path)
        .await
        .map_err(|_| LOCAL)?
        .is_file()
        || path.canonicalize().map_err(|_| LOCAL)? != path
    {
        return Err(LOCAL.into());
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .await
        .map_err(|_| LOCAL)?
        .take(EDIT_LIMIT + 1)
        .read_to_end(&mut buf)
        .await
        .map_err(|_| LOCAL)?;
    if buf.len() as u64 > EDIT_LIMIT {
        return Err(LOCAL.into());
    }
    Ok(buf)
}
async fn compare(
    s: &SftpSession,
    local: PathBuf,
    remote: String,
    ignore: &[String],
) -> Result<Value> {
    let mut pending = vec![(local, remote, String::new(), true, true)];
    let mut out = vec![];
    let mut count = 0;
    let mut budget = 32 * LIMIT;
    while let Some((local, remote, prefix, exists, has_local)) = pending.pop() {
        if prefix.matches('/').count() > 16 {
            return Err("最多 16 层".into());
        }
        let mut targets = BTreeMap::new();
        if exists {
            for row in s.read_dir(&remote).await.map_err(|_| FAILED)? {
                let name = row.file_name();
                if skip(&name, ignore) {
                    continue;
                }
                targets.insert(name, row.metadata().clone());
                if targets.len() > 1000 {
                    return Err("请缩小远端目录范围".into());
                }
            }
        }
        if has_local {
            let mut list = fs::read_dir(&local).await.map_err(|_| LOCAL)?;
            while let Some(file) = list.next_entry().await.map_err(|_| LOCAL)? {
                let name = file.file_name().into_string().map_err(|_| LOCAL)?;
                if skip(&name, ignore) {
                    continue;
                }
                count += 1;
                if count > 500 {
                    return Err("最多对比 500 项，请选择子目录或增加忽略规则".into());
                }
                let relative = format!("{prefix}{name}");
                let dest = batch::child(&remote, &name);
                let other = targets.remove(&name);
                let m = fs::symlink_metadata(file.path()).await.map_err(|_| LOCAL)?;
                if m.is_dir() && other.as_ref().is_none_or(|v| v.is_dir()) {
                    pending.push((
                        file.path(),
                        dest,
                        format!("{relative}/"),
                        other.is_some(),
                        true,
                    ));
                    continue;
                }
                let mut version = String::new();
                let mut source = String::new();
                let state = if !m.is_file() || other.as_ref().is_some_and(|v| !v.is_regular()) {
                    "类型冲突"
                } else if m.len() > EDIT_LIMIT
                    || other.as_ref().and_then(|m| m.size).unwrap_or(0) > EDIT_LIMIT
                {
                    "超出限制"
                } else {
                    let bytes = local_bytes(&file.path()).await?;
                    budget = budget
                        .checked_sub(bytes.len() as u64)
                        .ok_or("请缩小范围，单次最多对比 32 MiB")?;
                    source = digest(&bytes);
                    if other.is_none() {
                        "新增"
                    } else {
                        let mut content = vec![];
                        s.open(&dest)
                            .await
                            .map_err(|_| FAILED)?
                            .take(EDIT_LIMIT + 1)
                            .read_to_end(&mut content)
                            .await
                            .map_err(|_| FAILED)?;
                        budget = budget
                            .checked_sub(content.len() as u64)
                            .ok_or("请缩小对比范围")?;
                        version = digest(&content);
                        if version == source {
                            "一致"
                        } else if content.contains(&0)
                            || bytes.contains(&0)
                            || std::str::from_utf8(&bytes).is_err()
                            || std::str::from_utf8(&content).is_err()
                        {
                            "二进制冲突"
                        } else {
                            "覆盖"
                        }
                    }
                };
                out.push(json!({"name":relative,"state":state,"version":version,"source":source,"size":m.len()}));
            }
        }
        for (name, meta) in targets {
            count += 1;
            if count > 500 {
                return Err("最多对比 500 项".into());
            }
            let path = batch::child(&remote, &name);
            let relative = format!("{prefix}{name}");
            if meta.is_dir() {
                pending.push((local.join(&name), path, format!("{relative}/"), true, false));
                continue;
            }
            if !meta.is_regular() || meta.size.unwrap_or(u64::MAX) > EDIT_LIMIT {
                out.push(json!({"name":relative,"state":"超出限制或类型冲突"}));
                continue;
            }
            let data = remote_data(s, &path).await?;
            budget = budget
                .checked_sub(data.len() as u64)
                .ok_or("请缩小对比范围")?;
            out.push(json!({"name":relative,"state":"仅远端","version":digest(&data),"source":"","size":data.len()}));
        }
        if out.len() > 1000 {
            return Err("请缩小目录范围".into());
        }
    }
    Ok(json!(out))
}

async fn remote_data(s: &SftpSession, path: &str) -> Result<Vec<u8>> {
    if !s
        .symlink_metadata(path)
        .await
        .map_err(|_| CHANGED)?
        .is_regular()
        || s.canonicalize(path).await.map_err(|_| CHANGED)? != path
    {
        return Err(CHANGED.into());
    }
    let mut bytes = vec![];
    s.open(path)
        .await
        .map_err(|_| FAILED)?
        .take(EDIT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > EDIT_LIMIT {
        return Err(CHANGED.into());
    }
    Ok(bytes)
}
async fn receive(s: &SftpSession, dir: &Path, r: &Request, parts: &[&str]) -> Result<Value> {
    use std::io::Write;
    let bytes = remote_data(s, &batch::child(&r.remote, &r.name)).await?;
    if digest(&bytes) != r.version {
        return Err(CHANGED.into());
    }
    let mut parent = dir.to_owned();
    for folder in &parts[..parts.len() - 1] {
        parent.push(folder);
        if !parent.try_exists().map_err(|_| LOCAL)? {
            fs::create_dir(&parent).await.map_err(|_| LOCAL)?
        }
        if !fs::symlink_metadata(&parent)
            .await
            .map_err(|_| LOCAL)?
            .is_dir()
            || parent.canonicalize().map_err(|_| LOCAL)? != parent
        {
            return Err(LOCAL.into());
        }
    }
    let file = dir.join(&r.name);
    let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(|_| LOCAL)?;
    tmp.write_all(&bytes).map_err(|_| LOCAL)?;
    tmp.as_file().sync_all().map_err(|_| LOCAL)?;
    if r.text.is_empty() {
        tmp.persist_noclobber(file).map_err(|_| CHANGED)?;
        return Ok(Value::Null);
    }
    let old = local_bytes(&file).await?;
    if digest(&old) != r.text
        || [&old, &bytes]
            .iter()
            .any(|v| v.contains(&0) || std::str::from_utf8(v).is_err())
    {
        return Err(CHANGED.into());
    }
    let backup = parent.join(format!(
        "{}.opshub-{}.bak",
        parts.last().ok_or(LOCAL)?,
        uuid::Uuid::new_v4()
    ));
    let mut bak = tempfile::NamedTempFile::new_in(&parent).map_err(|_| LOCAL)?;
    bak.write_all(&old).map_err(|_| LOCAL)?;
    bak.as_file().sync_all().map_err(|_| LOCAL)?;
    bak.persist_noclobber(&backup).map_err(|_| LOCAL)?;
    if local_bytes(&backup).await? != old || local_bytes(&file).await? != old {
        return Err(CHANGED.into());
    }
    tmp.persist(file).map_err(|_| LOCAL)?;
    Ok(json!({"backup":backup}))
}
pub(super) async fn run(s: &SftpSession, live: &Live, r: &Request) -> Result<Value> {
    let root = live.root.lock().map_err(|_| LOCAL)?.clone().ok_or(LOCAL)?;
    if r.mode != root_id(&root)
        || !r.remote.starts_with('/')
        || s.canonicalize(&r.remote).await.map_err(|_| FAILED)? != r.remote
    {
        return Err(CHANGED.into());
    }
    apply(s, &root, r).await
}
async fn apply(s: &SftpSession, root: &Path, r: &Request) -> Result<Value> {
    let dir = local_path(root, &r.local)?;
    if r.action == "compareDirs" {
        return compare(s, dir, r.remote.clone(), &r.names).await;
    }
    let mut path = r.remote.clone();
    let parts: Vec<_> = r.name.split('/').collect();
    if parts.len() > 17 || !parts.iter().all(|n| filename(n)) {
        return Err(CHANGED.into());
    }
    if r.action == "syncDownload" {
        return receive(s, &dir, r, &parts).await;
    }
    if matches!(r.action.as_str(), "distributePreview" | "distributeFile") {
        return distribute::run(s, &dir, r).await;
    }
    let bytes = local_bytes(&dir.join(&r.name)).await?;
    if digest(&bytes) != r.text {
        return Err(CHANGED.into());
    }
    for name in &parts[..parts.len() - 1] {
        path = batch::child(&path, name);
        if s.symlink_metadata(&path).await.is_err() {
            operations::absent(s, &path).await?;
            s.create_dir(&path).await.map_err(|_| FAILED)?;
        }
        if !s
            .symlink_metadata(&path)
            .await
            .map_err(|_| FAILED)?
            .is_dir()
            || s.canonicalize(&path).await.map_err(|_| FAILED)? != path
        {
            return Err(CHANGED.into());
        }
    }
    path = batch::child(&path, parts.last().ok_or(CHANGED)?);
    if !r.version.is_empty() {
        if !s
            .symlink_metadata(&path)
            .await
            .map_err(|_| FAILED)?
            .is_regular()
        {
            return Err(CHANGED.into());
        }
        return edit(
            s,
            &path,
            &Request {
                text: String::from_utf8(bytes).map_err(|_| LOCAL)?,
                version: r.version.clone(),
                ..Default::default()
            },
            EDIT_LIMIT,
        )
        .await;
    }
    let mut f = create(s, &path).await?;
    f.write_all(&bytes).await.map_err(|_| FAILED)?;
    f.close().await.map_err(|_| FAILED)?;
    let mut verify = vec![];
    s.open(&path)
        .await
        .map_err(|_| FAILED)?
        .take(EDIT_LIMIT + 1)
        .read_to_end(&mut verify)
        .await
        .map_err(|_| FAILED)?;
    if bytes != verify {
        return Err(CHANGED.into());
    }
    Ok(Value::Null)
}
#[test]
fn ignore_filters() {
    let ignore = vec!["*.tmp".to_owned(), ".git".to_owned()];
    for key in ["x.tmp", ".git", "../escape", "a.opshub-1.bak"] {
        assert!(skip(key, &ignore));
    }
    assert!(!skip("sample.txt", &ignore));
}

#[tokio::test]
#[ignore = "只使用临时回环 SFTP"]
async fn ssh_fixture_sync() {
    let (a, secret, dir) = super::super::managed::tests::fixture();
    let (handle, _) = super::super::managed::connect(a, secret).await.unwrap();
    let s = open(&handle).await.unwrap();
    let root = dir.join("increment");
    std::fs::create_dir_all(root.join("x")).unwrap();
    std::fs::write(root.join("x/test.txt"), "old").unwrap();
    let remote = format!("/sync-{}", uuid::Uuid::new_v4());
    s.create_dir(&remote).await.unwrap();
    let mut r = Request {
        remote: remote.clone(),
        name: "x/test.txt".into(),
        text: digest(b"old"),
        action: "syncFile".into(),
        ..Default::default()
    };
    let mut distribution = Request {
        action: "distributePreview".into(),
        name: "test.txt".into(),
        local: "x".into(),
        remote: remote.clone(),
        ..Default::default()
    };
    let item = apply(&s, &root, &distribution).await.unwrap();
    assert_eq!(item["state"], "新增");
    distribution.action = "distributeFile".into();
    distribution.text = item["source"].as_str().unwrap().into();
    apply(&s, &root, &distribution).await.unwrap();
    assert!(apply(&s, &root, &distribution).await.is_err());
    distribution.action = "distributePreview".into();
    assert_eq!(
        apply(&s, &root, &distribution).await.unwrap()["state"],
        "一致"
    );
    std::fs::write(root.join("x/test.txt"), [0, 255, 1]).unwrap();
    let item = apply(&s, &root, &distribution).await.unwrap();
    assert_eq!(item["state"], "覆盖");
    distribution.action = "distributeFile".into();
    distribution.version = item["version"].as_str().unwrap().into();
    assert!(apply(&s, &root, &distribution).await.is_err());
    distribution.text = item["source"].as_str().unwrap().into();
    let done = apply(&s, &root, &distribution).await.unwrap();
    let backup = done["backup"].as_str().unwrap();
    assert_eq!(read_text(&s, backup).await.unwrap().0, "old");
    assert!(apply(&s, &root, &distribution).await.is_err());
    std::fs::write(root.join("x/test.txt"), "old").unwrap();
    s.remove_file(format!("{remote}/test.txt")).await.unwrap();
    let compare_now = || compare(&s, root.clone(), remote.clone(), &[]);
    assert_eq!(compare_now().await.unwrap()[0]["state"], "新增");
    apply(&s, &root, &r).await.unwrap();
    assert_eq!(compare_now().await.unwrap()[0]["state"], "一致");
    std::fs::write(root.join("x/test.txt"), "new").unwrap();
    assert_eq!(compare_now().await.unwrap()[0]["state"], "覆盖");
    assert!(apply(&s, &root, &r).await.is_err());
    r.text = digest(b"new");
    r.version = digest(b"changed");
    assert!(apply(&s, &root, &r).await.is_err());
    r.version = digest(b"old");
    r.action = "syncDownload".into();
    let bak = apply(&s, &root, &r).await.unwrap();
    assert_eq!(
        std::fs::read(bak["backup"].as_str().unwrap()).unwrap(),
        b"new"
    );
    assert_eq!(std::fs::read(root.join("x/test.txt")).unwrap(), b"old");
    assert!(apply(&s, &root, &r).await.is_err());
    std::fs::write(root.join("x/test.txt"), "new").unwrap();
    r.action = "syncFile".into();
    let result = apply(&s, &root, &r).await.unwrap();
    assert_eq!(
        read_text(&s, result["backup"].as_str().unwrap())
            .await
            .unwrap()
            .0,
        "old"
    );
    assert_eq!(compare_now().await.unwrap()[0]["state"], "一致");
}
