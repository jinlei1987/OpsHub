//! 在持有工作区独占租约后、首次打开仓库之前处理恢复。仅恢复管理的元数据，绝不执行包内脚本。
use crate::{audit, service::Service};
use ring::digest::{Context, SHA256};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tauri::State;
use uuid::Uuid;
const DB: &str = "workspace.sqlite";
const META: &str = "snapshot.json";
const REQUEST: &str = "restore.json";
const ROLLBACK: &str = "rollback.json";
const KEEP: usize = 7;
const FAIL: &str = "工作区备份不可用，请检查磁盘空间、文件完整性和目录权限";
type Result<T> = io::Result<T>;
fn bad() -> io::Error {
    io::Error::other(FAIL)
}
#[derive(Clone, Serialize, Deserialize)]
struct Snapshot {
    id: String,
    kind: String,
    created: u64,
    day: String,
    build: String,
    size: u64,
    connections: u64,
    assets: u64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    files: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct Selection {
    id: String,
    hash: String,
}
pub(crate) struct Backups {
    dir: PathBuf,
    root: PathBuf,
    notice: String,
}
fn regular(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(bad());
    }
    Ok(())
}
fn directory(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(bad());
    }
    Ok(())
}
fn hash(path: &Path) -> Result<String> {
    regular(path)?;
    let mut file = File::open(path)?;
    let mut state = Context::new(&SHA256);
    let mut buf = [0u8; 32768];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        state.update(&buf[..n]);
    }
    Ok(state
        .finish()
        .as_ref()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect())
}
fn sidecar(name: &str) -> bool {
    if name == "workspace.workspace" {
        return true;
    }
    name.strip_prefix("workspace.")
        .and_then(|n| n.strip_suffix(".workspace"))
        .is_some_and(|id| id == "demo" || Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id))
}
fn sidecars(dir: &Path) -> Result<Vec<String>> {
    let mut names = vec![];
    for file in fs::read_dir(dir)? {
        let file = file?;
        if let Some(n) = file.file_name().to_str().filter(|n| sidecar(n)) {
            regular(&file.path())?;
            names.push(n.to_owned());
        }
    }
    Ok(names)
}
fn atomic(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(bad)?)?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
fn json(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic(path, |f| f.write_all(&serde_json::to_vec(value)?))
}
fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    regular(path)?;
    if fs::metadata(path)?.len() > 2_000_000 {
        return Err(bad());
    }
    Ok(serde_json::from_reader(File::open(path)?)?)
}
fn check_db(path: &Path) -> Result<(u64, u64)> {
    regular(path)?;
    let db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| bad())?;
    let ok: String = db
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|_| bad())?;
    if ok != "ok" {
        return Err(bad());
    }
    let connections = db
        .query_row(
            "SELECT count(*) FROM dh_connection WHERE deleted=0 AND user_deleted=0",
            [],
            |r| r.get(0),
        )
        .map_err(|_| bad())?;
    // 数据库客户端的早期版本尚没有运维资源表。
    let has_assets: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dh_ops_asset')",
            [],
            |r| r.get(0),
        )
        .map_err(|_| bad())?;
    let assets = if has_assets {
        db.query_row(
            "SELECT count(*) FROM dh_ops_asset WHERE deleted=0 AND user_deleted=0",
            [],
            |r| r.get(0),
        )
        .map_err(|_| bad())?
    } else {
        0
    };
    Ok((connections, assets))
}
fn day() -> Result<String> {
    Connection::open_in_memory()
        .and_then(|db| db.query_row("SELECT date('now','localtime')", [], |r| r.get(0)))
        .map_err(|_| bad())
}
fn build() -> Result<String> {
    let meta = fs::metadata(std::env::current_exe()?)?;
    Ok(format!(
        "{}-{}-{}",
        env!("CARGO_PKG_VERSION"),
        meta.len(),
        meta.modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| bad())?
            .as_secs()
    ))
}
impl Backups {
    fn new(dir: &Path) -> Self {
        Self {
            dir: dir.into(),
            root: dir.join("workspace-backups"),
            notice: String::new(),
        }
    }
    fn init(&self) -> Result<()> {
        if !self.root.try_exists()? {
            fs::create_dir(&self.root)?;
        }
        directory(&self.root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    fn path(&self, id: &str) -> Result<PathBuf> {
        if Uuid::parse_str(id).map_err(|_| bad())?.to_string() != id {
            return Err(bad());
        }
        directory(&self.root)?;
        let dir = self.root.join(id);
        directory(&dir)?;
        Ok(dir)
    }
    fn manifest(&self, id: &str) -> Result<Snapshot> {
        let dir = self.path(id)?;
        let s: Snapshot = read(&dir.join(META))?;
        if s.id != id || !s.files.contains_key(DB) || s.files.keys().any(|n| n != DB && !sidecar(n))
        {
            return Err(bad());
        }
        Ok(s)
    }
    fn list(&self) -> Result<Vec<Snapshot>> {
        directory(&self.root)?;
        let mut all = vec![];
        for entry in fs::read_dir(&self.root)? {
            let id = entry?.file_name();
            if let Some(s) = id.to_str().and_then(|v| self.manifest(v).ok()) {
                all.push(s);
            }
        }
        all.sort_by_key(|v| std::cmp::Reverse(v.created));
        Ok(all)
    }
    fn capture(&self, kind: &str, day: String, build: String) -> Result<Snapshot> {
        self.init()?;
        let id = Uuid::new_v4().to_string();
        let temp = tempfile::tempdir_in(&self.root)?;
        let target = temp.path().join(DB);
        let current = self.dir.join(DB);
        regular(&current)?;
        // SQLite 自行读一致性快照，包括已提交的 WAL，禁止直接复制运行中的主文件。
        let db = Connection::open_with_flags(&current, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| bad())?;
        db.execute("VACUUM INTO ?1", [target.to_str().ok_or_else(bad)?])
            .map_err(|_| bad())?;
        drop(db);
        let (connections, assets) = check_db(&target)?;
        let mut names = sidecars(&self.dir)?;
        for name in &names {
            fs::copy(self.dir.join(name), temp.path().join(name))?;
        }
        names.push(DB.into());
        let mut files = BTreeMap::new();
        let mut size = 0;
        for name in names {
            let file = temp.path().join(&name);
            File::options().write(true).open(&file)?.sync_all()?;
            size += fs::metadata(&file)?.len();
            files.insert(name, hash(&file)?);
        }
        let s = Snapshot {
            id,
            kind: kind.into(),
            created: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| bad())?
                .as_micros() as u64,
            day,
            build,
            size,
            connections,
            assets,
            files,
        };
        json(&temp.path().join(META), &s)?;
        fs::rename(temp.path(), self.root.join(&s.id))?;
        Ok(s)
    }
    fn auto(&self, today: String, current: String) -> Result<()> {
        let list = self.list()?;
        let mut last = list
            .iter()
            .filter(|v| matches!(v.kind.as_str(), "daily" | "upgrade"));
        let prior = last.next();
        if prior.is_some_and(|s| s.day == today && s.build == current) {
            return Ok(());
        }
        let kind = if prior.is_some_and(|s| s.build == current) {
            "daily"
        } else {
            "upgrade"
        };
        let captured = self.capture(kind, today, current);
        audit("workspace_auto_backup", Uuid::nil(), captured.is_ok());
        captured?;
        // 只清理本应用登记的自动副本，手动和恢复前副本永远不参与轮换。
        for s in last.skip(KEEP - 2) {
            let dir = self.path(&s.id)?;
            if self.verify(&self.select(&s.id)?).is_ok() {
                for file in s.files.keys() {
                    fs::remove_file(dir.join(file))?;
                }
                fs::remove_file(dir.join(META))?;
                fs::remove_dir(dir)?;
            }
        }
        Ok(())
    }
    fn select(&self, id: &str) -> Result<Selection> {
        Ok(Selection {
            id: id.into(),
            hash: hash(&self.path(id)?.join(META))?,
        })
    }
    fn verify(&self, selection: &Selection) -> Result<Snapshot> {
        let dir = self.path(&selection.id)?;
        if hash(&dir.join(META))? != selection.hash {
            return Err(bad());
        }
        let s = self.manifest(&selection.id)?;
        for (name, expected) in &s.files {
            if hash(&dir.join(name))? != *expected {
                return Err(bad());
            }
        }
        check_db(&dir.join(DB))?;
        Ok(s)
    }
    fn apply(&self, selection: &Selection) -> Result<()> {
        let s = self.verify(selection)?;
        let source = self.path(&s.id)?;
        let previous = sidecars(&self.dir)?;
        // 仅在启动独占期执行。先完成旧库日志检查点，再原子替换每个文件。
        let db = Connection::open_with_flags(self.dir.join(DB), OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| bad())?;
        let mode: String = db
            .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
            .map_err(|_| bad())?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err(bad());
        }
        drop(db);
        for (file, expected) in &s.files {
            let path = self.dir.join(file);
            atomic(&path, |out| {
                io::copy(&mut File::open(source.join(file))?, out)?;
                Ok(())
            })?;
            if hash(&path)? != *expected {
                return Err(bad());
            }
        }
        for name in previous {
            if !s.files.contains_key(&name) {
                fs::remove_file(self.dir.join(name))?
            }
        }
        check_db(&self.dir.join(DB))?;
        Ok(())
    }
    fn resume(&mut self) -> Result<()> {
        let rollback = self.root.join(ROLLBACK);
        let pending = self.root.join(REQUEST);
        if rollback.try_exists()? {
            self.apply(&read(&rollback)?)?;
            if pending.try_exists()? {
                fs::remove_file(&pending)?
            }
            fs::remove_file(&rollback)?;
            self.notice = "上次恢复中断，已回到恢复前的工作区".into();
        } else if pending.try_exists()? {
            let result = (|| -> Result<()> {
                let selected: Selection = read(&pending)?;
                self.verify(&selected)?;
                let before = self.capture("before", day()?, build()?)?;
                let original = self.select(&before.id)?;
                json(&rollback, &original)?;
                fs::remove_file(&pending)?;
                self.apply(&selected)?;
                fs::remove_file(&rollback)?;
                Ok(())
            })();
            audit("workspace_restore", Uuid::nil(), result.is_ok());
            if result.is_err() {
                if rollback.try_exists()? {
                    self.apply(&read(&rollback)?)?;
                    fs::remove_file(&rollback)?;
                }
                if pending.try_exists()? {
                    fs::remove_file(&pending)?;
                }
                self.notice = "恢复失败，已保留原工作区。请检查备份和可用空间".into();
            } else {
                self.notice = "已恢复工作区，恢复前的副本已单独保存".into();
            }
        }
        Ok(())
    }
    pub(crate) fn startup(dir: &Path) -> Result<Self> {
        let mut backups = Self::new(dir);
        backups.init()?;
        backups.resume()?;
        if dir.join(DB).try_exists()? {
            let current = build()?;
            let upgrade = backups
                .list()?
                .iter()
                .find(|s| matches!(s.kind.as_str(), "upgrade" | "daily"))
                .is_none_or(|s| s.build != current);
            if let Err(e) = backups.auto(day()?, current) {
                if upgrade {
                    return Err(e);
                }
                backups.notice = "自动备份失败，请检查可用空间并手动备份".into();
            }
        }
        Ok(backups)
    }
}
#[tauri::command]
pub async fn workspace_backups(
    state: State<'_, Backups>,
    service: State<'_, Service>,
    create: bool,
) -> std::result::Result<serde_json::Value, String> {
    let dir = state.dir.clone();
    let _lock = service.bin.lock.lock().await;
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let backups = Backups::new(&dir);
        if create {
            backups.capture("manual", day()?, build()?)?;
        }
        let mut items = backups.list()?;
        for item in &mut items {
            item.files.clear();
            item.build.clear();
        }
        Ok(items)
    })
    .await
    .map_err(|_| FAIL)?;
    if create {
        audit("workspace_manual_backup", Uuid::nil(), result.is_ok());
    }
    Ok(serde_json::json!({"items":result.map_err(|_|FAIL)?,"notice":state.notice}))
}
#[tauri::command]
pub async fn workspace_restore(
    app: tauri::AppHandle,
    state: State<'_, Backups>,
    id: String,
) -> std::result::Result<bool, String> {
    let dir = state.dir.clone();
    let (choice, info) = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let backups = Backups::new(&dir);
        let choice = backups.select(&id)?;
        let info = backups.verify(&choice)?;
        Ok((choice, info))
    })
    .await
    .map_err(|_| FAIL)?
    .map_err(|_| FAIL)?;
    let answer=rfd::AsyncMessageDialog::new().set_title("确认替换整个工作区？")
        .set_description(format!("将恢复 {} 的备份（{} 个连接、{} 个运维资源）。所有项目将回到备份时的密码和恢复密钥。当前工作区会另存，应用将重启并断开会话。",info.day,info.connections,info.assets))
        .set_buttons(rfd::MessageButtons::OkCancelCustom("恢复并重启".into(),"取消".into())).show().await;
    if !(matches!(answer,rfd::MessageDialogResult::Custom(ref s) if s=="恢复并重启")
        || answer == rfd::MessageDialogResult::Ok)
        || !crate::workspace::can_leave()
    {
        return Ok(false);
    }
    json(&state.root.join(REQUEST), &choice).map_err(|_| FAIL)?;
    app.request_restart();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::Repository;
    fn db(path: &Path) -> Repository {
        let repo = Repository(path.join(DB));
        repo.init().unwrap();
        repo.init_ops().unwrap();
        repo
    }
    #[test]
    fn daily_upgrade_retention_and_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        Repository(tmp.path().join(DB)).init().unwrap();
        let s = Backups::startup(tmp.path()).unwrap();
        assert_eq!(s.list().unwrap().len(), 1);
        let s = Backups::startup(tmp.path()).unwrap();
        assert_eq!(s.list().unwrap().len(), 1);
        let manual = s
            .capture("manual", day().unwrap(), build().unwrap())
            .unwrap();
        s.auto(day().unwrap(), "build-two".into()).unwrap();
        assert_eq!(s.list().unwrap()[0].kind, "upgrade");
        for i in 0..10 {
            s.auto(format!("day-{i}"), "build-two".into()).unwrap();
            s.auto(format!("day-{i}"), "build-two".into()).unwrap();
        }
        let items = s.list().unwrap();
        assert_eq!(items.len(), 8);
        assert!(items.iter().any(|v| v.id == manual.id));
        assert_eq!(items[0].day, "day-9");
        assert_eq!(items[6].day, "day-3");
        assert!(s.select("../outside").is_err());
    }
    #[test]
    fn startup_restore_round_trip_and_interrupted_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let r = db(dir);
        let file = dir.join("workspace.demo.workspace");
        fs::write(&file, b"fixture-a").unwrap();
        let s = Backups::startup(dir).unwrap();
        let selected = s.select(&s.list().unwrap()[0].id).unwrap();
        fs::write(&file, b"fixture-b").unwrap();
        fs::write(dir.join("workspace.workspace"), b"later").unwrap();
        fs::create_dir(dir.join("drivers")).unwrap();
        fs::write(dir.join("drivers/local"), b"unchanged").unwrap();
        r.open()
            .unwrap()
            .execute("INSERT INTO dh_connection(id,profile) VALUES('1','{}')", [])
            .unwrap();
        json(&s.root.join(REQUEST), &selected).unwrap();
        let s = Backups::startup(dir).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"fixture-a");
        assert!(!dir.join("workspace.workspace").exists());
        assert_eq!(check_db(&r.0).unwrap(), (0, 0));
        let before = s
            .list()
            .unwrap()
            .into_iter()
            .find(|x| x.kind == "before")
            .unwrap();
        json(&s.root.join(ROLLBACK), &s.select(&before.id).unwrap()).unwrap();
        let s = Backups::startup(dir).unwrap();
        assert!(s.notice.contains("中断"));
        assert_eq!(fs::read(file).unwrap(), b"fixture-b");
        assert_eq!(fs::read(dir.join("drivers/local")).unwrap(), b"unchanged");
        assert_eq!(check_db(&r.0).unwrap(), (1, 0));
        assert!(!s.root.join(ROLLBACK).exists());
    }
    #[test]
    fn corrupted_snapshot_never_overwrites_current() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = db(tmp.path());
        let s = Backups::startup(tmp.path()).unwrap();
        let id = s.list().unwrap()[0].id.clone();
        let choice = s.select(&id).unwrap();
        json(&s.root.join(REQUEST), &choice).unwrap();
        fs::write(s.path(&id).unwrap().join(DB), b"bad").unwrap();
        let before = hash(&repo.0).unwrap();
        let s = Backups::startup(tmp.path()).unwrap();
        assert!(s.notice.contains("失败"));
        assert_eq!(before, hash(&repo.0).unwrap());
    }
}
