// 不持久化凭据或文件内容。清单只写一次，更新断点时仅替换小型游标文件。
use super::*;
use crate::{project_keys, service::Service};
use std::io::Write;
const STORE: &str = "无法读写加密断点，请核对项目解锁状态与磁盘空间";
#[derive(serde::Serialize, Deserialize)]
struct Manifest {
    host: Asset,
    credential: String,
    local: PathBuf,
    remote: String,
    name: String,
    upload: bool,
    #[serde(default)]
    policy: Conflict,
    items: Vec<Item>,
    total: u64,
}
#[derive(serde::Serialize, Deserialize)]
struct Cursor {
    #[serde(default)]
    skipped: usize,
    #[serde(default)]
    renamed: Vec<String>,
    done: usize,
    bytes: u64,
    partial: Option<String>,
}
pub(super) struct Checkpoint {
    directory: PathBuf,
    id: String,
    project: String,
}
fn directory(service: &Service, host: &Asset) -> Result<PathBuf> {
    let dir = service
        .db
        .0
        .parent()
        .ok_or(STORE)?
        .join("ssh-transfers")
        .join(uuid(&host.id)?.to_string());
    std::fs::create_dir_all(&dir).map_err(|_| STORE)?;
    Ok(dir)
}
impl Checkpoint {
    pub(super) fn new(service: &Service, host: &Asset, id: &str) -> Result<Self> {
        Ok(Self {
            directory: directory(service, host)?,
            id: uuid(id)?.to_string(),
            project: host.project.clone(),
        })
    }
    fn path(&self, ext: &str) -> PathBuf {
        self.directory.join(format!("{}.{ext}", self.id))
    }
    fn aad(&self, ext: &str) -> String {
        format!("ssh-transfer-v1/{}/{}/{ext}", self.project, self.id)
    }
    fn key(&self) -> Result<zeroize::Zeroizing<Vec<u8>>> {
        project_keys::snapshot(&format!("ssh-transfer-v1/{}", self.project), false)
    }
    fn write(&self, ext: &str, v: &impl serde::Serialize) -> Result<()> {
        let data = serde_json::to_vec(v).map_err(|_| STORE)?;
        if data.len() > 24 * 1024 * 1024 {
            return Err(STORE.into());
        }
        let blob = project_keys::seal(&self.key()?, &self.aad(ext), &data)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.directory).map_err(|_| STORE)?;
        tmp.write_all(&blob).map_err(|_| STORE)?;
        tmp.persist(self.path(ext)).map_err(|_| STORE)?;
        Ok(())
    }
    fn read<T: serde::de::DeserializeOwned>(&self, ext: &str) -> Result<T> {
        let path = self.path(ext);
        let m = std::fs::symlink_metadata(&path).map_err(|_| STORE)?;
        if !m.is_file() || m.len() > 25 * 1024 * 1024 {
            return Err(STORE.into());
        }
        let data = project_keys::open(
            &self.key()?,
            &self.aad(ext),
            std::fs::read(path).map_err(|_| STORE)?,
        )?;
        serde_json::from_slice(&data).map_err(|_| STORE.into())
    }
    pub(super) fn start(&self, p: &Plan, a: &Asset) -> Result<()> {
        self.write(
            "manifest",
            &Manifest {
                host: a.clone(),
                credential: a.key_ref.clone(),
                local: p.local.clone(),
                remote: p.remote.clone(),
                name: p.name.clone(),
                upload: p.upload,
                policy: p.policy,
                items: p.items.clone(),
                total: p.total,
            },
        )?;
        self.save(p)
    }
    pub(super) fn save(&self, p: &Plan) -> Result<()> {
        self.write(
            "position",
            &Cursor {
                skipped: p.skipped,
                renamed: p.renamed.iter().take(3).cloned().collect(),
                done: p.done,
                bytes: p.bytes,
                partial: p.partial.clone(),
            },
        )
    }
    pub(super) fn clear(&self) -> Result<()> {
        for ext in ["manifest", "position"] {
            if let Err(e) = std::fs::remove_file(self.path(ext)) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(STORE.into());
                }
            }
        }
        Ok(())
    }
    fn restore(&self, host: &Asset) -> Result<Plan> {
        let mut m: Manifest = self.read("manifest")?;
        m.host.key_ref = m.credential;
        if !managed::reusable(&m.host, host) {
            return Err(CHANGED.into());
        }
        let c: Cursor = self.read("position")?;
        if c.done >= m.items.len() || c.bytes > m.total {
            return Err(CHANGED.into());
        }
        Ok(Plan {
            local: m.local,
            remote: m.remote,
            name: m.name,
            upload: m.upload,
            policy: m.policy,
            skipped: c.skipped,
            renamed: c.renamed,
            items: m.items,
            total: m.total,
            done: c.done,
            bytes: c.bytes,
            partial: c.partial,
        })
    }
}
#[tauri::command]
pub fn ssh_transfer_restore(
    service: State<Service>,
    jobs: State<Jobs>,
    links: State<Links>,
    session: String,
) -> Result<Value> {
    let live = links.get(&session)?;
    let host = &live.asset;
    project_keys::guard(&host.project)?;
    let mut rows = vec![];
    let mut skipped = 0;
    for file in std::fs::read_dir(directory(&service, host)?)
        .map_err(|_| STORE)?
        .flatten()
    {
        let path = file.path();
        if path.extension().and_then(|e| e.to_str()) != Some("manifest") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|id| uuid(id).is_ok())
        else {
            continue;
        };
        let checkpoint = Checkpoint::new(&service, host, id)?;
        let Ok(plan) = checkpoint.restore(host) else {
            skipped += 1;
            continue;
        };
        let mut map = jobs.map.lock().map_err(|_| FAILED)?;
        if map.contains_key(id) {
            continue;
        }
        if map.len() >= 256 {
            skipped += 1;
            continue;
        }
        rows.push(json!({
            "id": id, "bytes": plan.bytes, "total": plan.total,
            "count": plan.items.len(), "completed": plan.done,
            "path": plan.path(&plan.name),
            "request": {
                "name": plan.name, "policy":plan.policy, "local": plan.local, "remote": plan.remote,
                "action": if plan.upload { "upload" } else { "download" },
                "rootId": root_id(&plan.local)
            }
        }));
        map.insert(
            id.into(),
            Arc::new(Job {
                host: host.clone(),
                signal: watch::channel(Signal::Run).0,
                plan: plan.into(),
                checkpoint,
            }),
        );
    }
    Ok(json!({"rows":rows,"skipped":skipped}))
}

#[tokio::test]
#[ignore = "isolated project locker"]
async fn isolated_transfer_checkpoint_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let mut svc = crate::tests::service();
    svc.db.0 = dir.path().join("fixture.sqlite");
    svc.db.init().unwrap();
    svc.db.init_ops().unwrap();
    project_keys::init(&svc.db).unwrap();
    let password = uuid::Uuid::new_v4().to_string();
    project_keys::access_fixture("", &password, true);
    let mut host = Asset {
        id: uuid::Uuid::new_v4().to_string(),
        kind: "ssh".into(),
        key_ref: "fixture-key".into(),
        ssh: Some(managed::Options {
            mode: "password".into(),
            fingerprint: "verified".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = uuid::Uuid::new_v4().to_string();
    let c = Checkpoint::new(&svc, &host, &id).unwrap();
    let mut p = Plan::new(
        dir.path().into(),
        "/private-remote".into(),
        "demo".into(),
        false,
    );
    p.items.push(Item {
        name: "demo".into(),
        dir: false,
        size: 1024,
        modified: Some(123),
    });
    p.total = 1024;
    c.start(&p, &host).unwrap();
    p.partial = Some("temporary-name".into());
    p.bytes = 512;
    c.save(&p).unwrap();
    for ext in ["manifest", "position"] {
        let raw = std::fs::read(c.path(ext)).unwrap();
        for v in ["private-remote", "fixture-key", "temporary-name"] {
            assert!(!String::from_utf8_lossy(&raw).contains(v));
        }
    }
    drop(c);
    // 新进程没有父进程的解锁缓存，必须重新解锁并从磁盘读取两个文件。
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(dir.path())
        .args(["--ignored", "checkpoint_read_after_restart"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    writeln!(pipe, "{password} {} {id}", host.id).unwrap();
    drop(pipe);
    assert!(child.wait().unwrap().success());
    assert!(dir.path().join("read-ok").exists());
    let restored = Checkpoint::new(&svc, &host, &id).unwrap();
    let found = restored.restore(&host).unwrap();
    assert_eq!(found.bytes, 512);
    assert_eq!(found.partial, p.partial);
    assert!(found.items == p.items);
    host.key_ref.clear();
    assert!(restored.restore(&host).is_err());
    host.key_ref = "fixture-key".into();
    std::fs::write(restored.path("position"), b"invalid").unwrap();
    assert!(restored.restore(&host).is_err());
    restored.clear().unwrap();
    assert!(!restored.path("manifest").exists());
}

#[test]
#[ignore = "child of isolated_transfer_checkpoint_roundtrip"]
fn checkpoint_read_after_restart() {
    let dir = std::env::current_dir().unwrap();
    if !dir.join("fixture.sqlite").is_file() {
        return;
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let mut fields = line.split_whitespace();
    let password = fields.next().unwrap();
    let host = Asset {
        id: fields.next().unwrap().into(),
        kind: "ssh".into(),
        key_ref: "fixture-key".into(),
        ssh: Some(managed::Options {
            mode: "password".into(),
            fingerprint: "verified".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut svc = crate::tests::service();
    svc.db.0 = dir.join("fixture.sqlite");
    project_keys::init(&svc.db).unwrap();
    let cp = Checkpoint::new(&svc, &host, fields.next().unwrap()).unwrap();
    assert!(cp.restore(&host).is_err());
    project_keys::access_fixture("", password, false);
    let plan = cp.restore(&host).unwrap();
    assert_eq!(plan.bytes, 512);
    assert_eq!(plan.partial.as_deref(), Some("temporary-name"));
    std::fs::write(dir.join("read-ok"), []).unwrap();
}
