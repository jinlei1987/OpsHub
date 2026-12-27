//! 每个项目独立随机主密钥。只有用户明确选择迁移时才读取旧系统凭据。
use crate::{credentials, repository::Repository};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{Mutex, OnceLock},
};
use zeroize::Zeroizing;

pub(crate) mod portable;
pub mod recovery;
#[derive(serde::Serialize)]
pub struct AccessResult {
    count: usize,
    recovery: Option<String>,
}

type Result<T> = std::result::Result<T, String>;
type Key = Zeroizing<[u8; 32]>;
const FAIL: &str = "无法验证项目加密数据，操作已停止";
pub(crate) const DB: &str = "dev.datahub.desktop";
const LEGACY: &str = "dev.datahub.recycle";
static LIVE: OnceLock<Locker> = OnceLock::new();
pub(crate) struct Locker {
    repo: Repository,
    keys: Mutex<HashMap<String, Key>>,
    // 串行化解锁、改密和归档，避免归档后迟到的解锁请求重新填充缓存。
    access_lock: Mutex<()>,
}

pub fn init(db: &Repository) -> Result<()> {
    LIVE.set(Locker::new(Repository(db.0.clone()))?)
        .map_err(|_| FAIL.into())
}
pub(crate) fn live() -> Result<&'static Locker> {
    LIVE.get().ok_or(FAIL.into())
}
fn scope(p: &str) -> &str {
    if p == "builtin:demo" {
        ""
    } else {
        p
    }
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| FAIL)?;
    Ok(bytes)
}
fn derive(password: &str, salt: &[u8]) -> Result<Key> {
    if password.chars().count() < 8
        || password.trim().is_empty()
        || password.len() > 1024
        || salt.len() != 16
    {
        return Err("项目密码至少 8 个字符，最多 1024 字节，不能全为空格".into());
    }
    let mut key = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        key.as_mut(),
    );
    Ok(key)
}
fn cipher(key: &[u8]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key).map_err(|_| FAIL)?,
    ))
}
pub fn seal(key: &[u8], aad: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    let mut data = plain.to_vec();
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad.as_bytes()),
            &mut data,
        )
        .map_err(|_| FAIL)?;
    data.extend_from_slice(&nonce);
    Ok(data)
}
pub fn open(key: &[u8], aad: &str, mut data: Vec<u8>) -> Result<Vec<u8>> {
    let split = data.len().checked_sub(12).ok_or(FAIL)?;
    let (payload, nonce) = data.split_at_mut(split);
    let size = cipher(key)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(nonce).map_err(|_| FAIL)?,
            Aad::from(aad.as_bytes()),
            payload,
        )
        .map_err(|_| FAIL)?
        .len();
    data.truncate(size);
    Ok(data)
}
fn store(
    db: &Connection,
    p: &str,
    service: &str,
    id: &str,
    key: &[u8],
    value: &[u8],
) -> Result<()> {
    let aad = format!("opshub-secret-v1/{p}/{service}/{id}");
    let data = seal(key, &aad, value)?;
    db.execute("INSERT INTO dh_project_secret(project_id,service,reference,payload) VALUES(?1,?2,?3,?4)
    ON CONFLICT(project_id,service,reference) DO UPDATE SET payload=excluded.payload,deleted=0,user_deleted=0,updated_at=CURRENT_TIMESTAMP",params![p,service,id,data]).map_err(|_|FAIL)?;
    if Zeroizing::new(read(db, p, service, id, key)?).as_slice() != value {
        return Err(FAIL.into());
    }
    Ok(())
}
fn read(db: &Connection, p: &str, service: &str, id: &str, key: &[u8]) -> Result<Vec<u8>> {
    let data=db.query_row("SELECT payload FROM dh_project_secret WHERE project_id=?1 AND service=?2 AND reference=?3 AND deleted=0 AND user_deleted=0",params![p,service,id],|r|r.get(0)).optional().map_err(|_|FAIL)?.ok_or("需要重新认证")?;
    open(key, &format!("opshub-secret-v1/{p}/{service}/{id}"), data)
}
// 创建、解锁和修改密码共用同一种主密钥封装；项目 ID 始终参与认证。
fn wrap_key(p: &str, password: &str, key: &Key) -> Result<([u8; 16], Vec<u8>)> {
    let salt = random::<16>()?;
    let wrapping = derive(password, &salt)?;
    let aad = format!("opshub-project-v1/{p}");
    let wrapped = seal(wrapping.as_ref(), &aad, key.as_ref())?;
    if Zeroizing::new(open(wrapping.as_ref(), &aad, wrapped.clone())?).as_slice() != key.as_ref() {
        return Err(FAIL.into());
    }
    Ok((salt, wrapped))
}

fn unlock_key(db: &Connection, p: &str, password: &str) -> Result<(Key, Vec<u8>)> {
    let (salt, wrapped): (Vec<u8>, Vec<u8>) = db
        .query_row(
            "SELECT salt,wrapped FROM dh_project_key
         WHERE project_id=?1 AND deleted=0 AND user_deleted=0",
            [p],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "请先设置项目密码")?;
    let raw = Zeroizing::new(
        open(
            derive(password, &salt)?.as_ref(),
            &format!("opshub-project-v1/{p}"),
            wrapped.clone(),
        )
        .map_err(|_| "项目密码错误或密钥已损坏")?,
    );
    let key = Zeroizing::new(raw.as_slice().try_into().map_err(|_| FAIL)?);
    Ok((key, wrapped))
}
impl Locker {
    pub(crate) fn new(repo: Repository) -> Result<Self> {
        repo.open()?.execute_batch("CREATE TABLE IF NOT EXISTS dh_project_key(
    project_id TEXT PRIMARY KEY,salt BLOB NOT NULL,wrapped BLOB NOT NULL,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,updated_at TEXT DEFAULT CURRENT_TIMESTAMP,deleted INTEGER DEFAULT 0,user_deleted INTEGER DEFAULT 0);
    CREATE TABLE IF NOT EXISTS dh_project_recovery(
    project_id TEXT PRIMARY KEY,payload BLOB NOT NULL,binding BLOB NOT NULL,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,updated_at TEXT DEFAULT CURRENT_TIMESTAMP,deleted INTEGER DEFAULT 0,user_deleted INTEGER DEFAULT 0);
    CREATE TABLE IF NOT EXISTS dh_project_secret(
    project_id TEXT NOT NULL,service TEXT NOT NULL,reference TEXT NOT NULL,payload BLOB,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,updated_at TEXT DEFAULT CURRENT_TIMESTAMP,deleted INTEGER DEFAULT 0,user_deleted INTEGER DEFAULT 0,
    PRIMARY KEY(project_id,service,reference));").map_err(|_|FAIL)?;
        Ok(Self {
            repo,
            keys: Mutex::default(),
            access_lock: Mutex::default(),
        })
    }
    fn key(&self, p: &str) -> Result<Key> {
        self.keys
            .lock()
            .map_err(|_| FAIL)?
            .get(p)
            .cloned()
            .ok_or_else(|| format!("PROJECT_LOCKED:{p}"))
    }
    #[cfg(test)]
    pub(crate) fn seed_fixture(&self, p: &str) {
        self.keys
            .lock()
            .unwrap()
            .insert(p.to_owned(), Zeroizing::new(random::<32>().unwrap()));
    }
    fn change_password(&self, p: &str, old: &str, new: &str) -> Result<()> {
        self.rewrap(p, old, new, false).map(|_| ())
    }
    pub(crate) fn archive(&self, p: &str, restore: bool) -> Result<()> {
        let _lock = self
            .access_lock
            .try_lock()
            .map_err(|_| "正在处理项目密码，请稍后重试")?;
        if !restore {
            self.guard(p)?;
        }
        self.repo.archive_project(p, restore)?;
        self.lock_project(p)
    }
    pub(crate) fn lock_current(&self, p: &str) -> Result<()> {
        let _lock = self
            .access_lock
            .try_lock()
            .map_err(|_| "正在处理项目密码，请稍后重试")?;
        self.lock_project(p)
    }
    fn lock_project(&self, p: &str) -> Result<()> {
        self.keys.lock().map_err(|_| FAIL)?.remove(p);
        Ok(())
    }
    pub(crate) fn guard(&self, p: &str) -> Result<()> {
        self.key(p).map(|_| ())
    }
    pub(crate) fn transfer(
        &self,
        db: &Connection,
        from: &str,
        to: &str,
        service: &str,
        id: &str,
    ) -> Result<()> {
        let data = Zeroizing::new(
            read(db, from, service, id, self.key(from)?.as_ref())
                .map_err(|_| "无法读取原项目凭据，请先导入旧系统凭据、重新认证或取消记住")?,
        );
        store(db, to, service, id, self.key(to)?.as_ref(), &data)?;
        clear(db, from, service, id)
    }
    #[cfg(test)]
    fn import_unlocked(
        &self,
        p: &str,
        reader: impl Fn(&str, &str) -> std::result::Result<Vec<u8>, credentials::Error>,
    ) -> Result<usize> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        let key = self.key(p)?;
        if !p.is_empty() {
            self.repo.require_existing(p)?;
        }
        let mut db = self.repo.open()?;
        let tx = db.transaction().map_err(|_| FAIL)?;
        let count = import(&tx, p, key.as_ref(), reader)?;
        tx.commit().map_err(|_| FAIL)?;
        Ok(count)
    }
    fn access(
        &self,
        p: &str,
        password: &str,
        setup: bool,
        name: Option<&str>,
        migrate: bool,
    ) -> Result<AccessResult> {
        self.access_with(p, password, setup, name, migrate, |_, _| Ok(()))
    }
    fn access_with(
        &self,
        p: &str,
        password: &str,
        setup: bool,
        name: Option<&str>,
        migrate: bool,
        write: impl FnOnce(&Connection, &[u8]) -> Result<()>,
    ) -> Result<AccessResult> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        let mut db = self.repo.open()?;
        if name.is_none() && !p.is_empty() {
            self.repo.require_existing(p)?;
        }
        let mut count = 0;
        let mut recovery = None;
        let key = if setup {
            let key = Zeroizing::new(random::<32>()?);
            let (salt, wrapped) = wrap_key(p, password, &key)?;
            let tx = db.transaction().map_err(|_| FAIL)?;
            if let Some(name) = name {
                tx.execute(
                    "INSERT INTO dh_ops_project(id,name) VALUES(?1,?2)",
                    params![p, name],
                )
                .map_err(|_| "名称重复或项目已失效")?;
            }
            tx.execute(
                "INSERT INTO dh_project_key(project_id,salt,wrapped) VALUES(?1,?2,?3)",
                params![p, salt, wrapped],
            )
            .map_err(|_| "项目已设置密码或无法写入，请重新打开")?;
            write(&tx, key.as_ref())?;
            recovery = Some(recovery::issue(&tx, p, &key, &wrapped, false)?);
            if migrate {
                count = import(&tx, p, key.as_ref(), credentials::get_generic_password)?;
            }
            tx.commit().map_err(|_| FAIL)?;
            key
        } else {
            let (key, _) = unlock_key(&db, p, password)?;
            if migrate {
                let tx = db.transaction().map_err(|_| FAIL)?;
                count = import(&tx, p, key.as_ref(), credentials::get_generic_password)?;
                tx.commit().map_err(|_| FAIL)?;
            }
            key
        };
        self.keys.lock().map_err(|_| FAIL)?.insert(p.into(), key);
        Ok(AccessResult { count, recovery })
    }
}
// 检测只核对本地引用。取消记住的记录也要排除，不能从旧系统恢复已清除的密码。
fn legacy_candidates(
    db: &Connection,
    p: &str,
    include_backup: bool,
) -> Result<Vec<(String, String)>> {
    let mut q = db.prepare(
        "WITH refs(service, reference) AS (
            SELECT ?2, d.id FROM dh_connection d
            LEFT JOIN dh_ops_link l ON d.id=l.connection_id AND l.deleted=0 AND l.user_deleted=0
            WHERE COALESCE(l.project_id,'')=?1 AND d.remembered=1 AND d.deleted=0 AND d.user_deleted=0
            UNION
            SELECT CASE json_extract(profile,'$.kind') WHEN 'ssh' THEN 'dev.datahub.ssh'
                ELSE 'dev.datahub.models' END, key_ref FROM dh_ops_asset
            WHERE project_id=?1 AND key_ref<>'' AND deleted=0 AND user_deleted=0
            UNION SELECT ?3, 'master-v1' WHERE ?4
        )
        SELECT service, reference FROM refs r WHERE NOT EXISTS (
            SELECT 1 FROM dh_project_secret s
            WHERE s.project_id=?1 AND s.service=r.service AND s.reference=r.reference
        ) ORDER BY service, reference"
    ).map_err(|_| FAIL)?;
    let rows = q
        .query_map(params![p, DB, LEGACY, include_backup], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|_| FAIL)?;
    rows.collect::<rusqlite::Result<_>>()
        .map_err(|_| FAIL.into())
}
fn import(
    db: &Connection,
    p: &str,
    key: &[u8],
    reader: impl Fn(&str, &str) -> std::result::Result<Vec<u8>, credentials::Error>,
) -> Result<usize> {
    let mut count = 0;
    for (service, id) in legacy_candidates(db, p, true)? {
        match reader(&service, &id) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                store(db, p, &service, &id, key, &bytes)?;
                count += 1;
            }
            Err(credentials::Error::Missing) => continue,
            Err(_) => return Err("旧凭据读取未获授权，导入已回退。可稍后从项目锁菜单重试".into()),
        }
    }
    Ok(count)
}
// 测试进程可同时运行多个独立夹具。桌面进程只有持有工作区租约的仓库。
pub fn managed(repo: &Repository) -> bool {
    #[cfg(test)]
    {
        LIVE.get().is_some_and(|l| l.repo.0 == repo.0)
    }
    #[cfg(not(test))]
    {
        let _ = repo;
        true
    }
}
pub fn guard(p: &str) -> Result<()> {
    live()?.key(scope(p)).map(|_| ())
}
pub fn create(p: &str, name: &str, password: String) -> Result<String> {
    live()?
        .access(p, &Zeroizing::new(password), true, Some(name), false)?
        .recovery
        .ok_or(FAIL.into())
}
pub fn put(db: &Connection, p: &str, service: &str, id: &str, value: &[u8]) -> Result<()> {
    let p = scope(p);
    store(db, p, service, id, live()?.key(p)?.as_ref(), value)
}
pub fn remove(db: &Connection, p: &str, service: &str, id: &str) -> Result<()> {
    guard(p)?;
    clear(db, p, service, id)
}
pub(crate) fn clear(db: &Connection, p: &str, service: &str, id: &str) -> Result<()> {
    db.execute("UPDATE dh_project_secret SET payload=NULL,deleted=1,user_deleted=1,updated_at=CURRENT_TIMESTAMP WHERE project_id=?1 AND service=?2 AND reference=?3",params![scope(p),service,id]).map_err(|_|FAIL)?;
    Ok(())
}
pub fn get(p: &str, service: &str, id: &str) -> Result<Vec<u8>> {
    let p = scope(p);
    let locker = live()?;
    read(
        &locker.repo.open()?,
        p,
        service,
        id,
        locker.key(p)?.as_ref(),
    )
}
pub fn snapshot(identity: &str, legacy: bool) -> Result<Zeroizing<Vec<u8>>> {
    let l = live()?;
    let p = if let Some(v) = identity
        .strip_prefix("ssh-file/")
        .or_else(|| identity.strip_prefix("ssh-recording-v1/"))
    {
        v.split('/').next().unwrap_or_default().to_string()
    } else if let Some(p) = identity
        .strip_prefix("ssh-book-v1/")
        .or_else(|| identity.strip_prefix("ssh-transfer-v1/"))
        .or_else(|| identity.strip_prefix("ops-monitor-v1/"))
        .or_else(|| identity.strip_prefix("opshub-workspace-v2/"))
        .or_else(|| identity.strip_prefix("opshub-archive-v2/"))
    {
        p.to_string()
    } else if let Some((id, _)) = identity.split_once(':') {
        l.repo.owner(crate::scope::root(id))?
    } else {
        String::new()
    };
    if legacy {
        get(&p, LEGACY, "master-v1").map(Zeroizing::new)
    } else {
        Ok(Zeroizing::new(l.key(&p)?.to_vec()))
    }
}
#[tauri::command]
pub fn project_status(project: String) -> Result<serde_json::Value> {
    let l = live()?;
    let p = scope(&project);
    if !p.is_empty() {
        l.repo.require_existing(p)?;
    }
    let (configured, recovery): (bool, bool) = l
        .repo
        .open()?
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM dh_project_key WHERE project_id=?1 AND deleted=0 AND user_deleted=0),
             EXISTS(SELECT 1 FROM dh_project_recovery WHERE project_id=?1 AND deleted=0 AND user_deleted=0)",
            [p],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| FAIL)?;
    // 旧副本密钥没有对应的资源引用，不能据此提示所有新项目导入。
    let pending = legacy_candidates(&l.repo.open()?, p, false)?.len();
    Ok(
        serde_json::json!({"configured":configured,"recovery":recovery,"unlocked":l.key(p).is_ok(),"legacyCount":pending}),
    )
}
// 单项事务避免一项未获授权时丢弃已经验证过的其他凭据。
impl Locker {
    fn import_report(
        &self,
        p: &str,
        only: Option<&str>,
        reader: impl Fn(&str, &str) -> std::result::Result<Vec<u8>, credentials::Error>,
    ) -> Result<Vec<serde_json::Value>> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        let key = self.key(p)?;
        if !p.is_empty() {
            self.repo.require_existing(p)?;
        }
        let mut db = self.repo.open()?;
        let mut rows = vec![];
        for (service, reference) in legacy_candidates(&db, p, true)? {
            let identity = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String)> {
                Ok((row.get(0)?, row.get(1)?))
            };
            let (id, label) = match service.as_str() {
                DB => db
                    .query_row(
                        "SELECT id,json_extract(profile,'$.name') FROM dh_connection WHERE id=?1",
                        [&reference],
                        identity,
                    )
                    .map_err(|_| FAIL)?,
                LEGACY => ("backup".into(), "旧副本密钥".into()),
                _ => db
                    .query_row(
                        "SELECT id,json_extract(profile,'$.name') FROM dh_ops_asset
                     WHERE project_id=?1 AND key_ref=?2 AND deleted=0 AND user_deleted=0",
                        params![p, reference],
                        identity,
                    )
                    .map_err(|_| FAIL)?,
            };
            if only.is_some_and(|v| v != id) {
                continue;
            }
            let outcome = match reader(&service, &reference) {
                Err(credentials::Error::Missing) => "未找到",
                Err(credentials::Error::Access) => "授权失败",
                Ok(value) => {
                    let data = Zeroizing::new(value);
                    let tx = db
                        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                        .map_err(|_| FAIL)?;
                    if !legacy_candidates(&tx, p, true)?
                        .contains(&(service.clone(), reference.clone()))
                    {
                        "状态已变化"
                    } else if store(&tx, p, &service, &reference, key.as_ref(), &data).is_err() {
                        "校验失败"
                    } else {
                        tx.commit().map_err(|_| FAIL)?;
                        "已导入"
                    }
                }
            };
            rows.push(serde_json::json!({"id":id,"label":label,"status":outcome}));
        }
        Ok(rows)
    }
}
#[tauri::command]
pub async fn project_import_legacy(
    project: String,
    only: Option<String>,
) -> Result<Vec<serde_json::Value>> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = scope(&project);
        let result = live()?.import_report(p, only.as_deref(), credentials::get_generic_password);
        crate::audit(
            "project_import",
            uuid::Uuid::parse_str(p).unwrap_or_default(),
            result
                .as_ref()
                .is_ok_and(|items| items.iter().all(|r| r["status"] == "已导入")),
        );
        result
    })
    .await
    .map_err(|_| FAIL)?
}
#[tauri::command]
pub async fn project_access(
    project: String,
    password: String,
    setup: bool,
    migrate: bool,
) -> Result<AccessResult> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let p = scope(&project);
        let result = live()?.access(p, &password, setup, None, migrate);
        crate::audit(
            if migrate {
                "project_import"
            } else if setup {
                "project_setup"
            } else {
                "project_unlock"
            },
            uuid::Uuid::parse_str(p).unwrap_or_default(),
            result.is_ok(),
        );
        result
    })
    .await
    .map_err(|_| FAIL)?
}
#[tauri::command]
pub async fn project_change_password(project: String, old: String, new: String) -> Result<()> {
    let old = Zeroizing::new(old);
    let new = Zeroizing::new(new);
    tauri::async_runtime::spawn_blocking(move || {
        let p = scope(&project);
        let result = live()?.change_password(p, &old, &new);
        crate::audit(
            "project_change_password",
            uuid::Uuid::parse_str(p).unwrap_or_default(),
            result.is_ok(),
        );
        result
    })
    .await
    .map_err(|_| FAIL)?
}
#[tauri::command]
pub fn project_lock(app: tauri::AppHandle) -> Result<()> {
    if !crate::workspace::can_leave() {
        return Err("已取消锁定".into());
    }
    // 进程重启同时清除终端、隧道、JDBC 子进程和 WebView 内的会话缓存。
    app.request_restart();
    Ok(())
}

#[cfg(test)]
pub fn unlock_fixture(p: &str) {
    access_fixture(p, &uuid::Uuid::new_v4().to_string(), true);
}
#[cfg(test)]
pub(crate) fn access_fixture(p: &str, password: &str, setup: bool) {
    live()
        .unwrap()
        .access(p, password, setup, None, false)
        .unwrap();
}
pub fn unlocked() -> Result<Vec<String>> {
    Ok(live()?
        .keys
        .lock()
        .map_err(|_| FAIL)?
        .keys()
        .cloned()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db(dir: &tempfile::TempDir) -> Locker {
        let r = Repository(dir.path().join("fixture.sqlite"));
        r.init().unwrap();
        r.init_ops().unwrap();
        Locker::new(r).unwrap()
    }
    #[test]
    fn lock_current_preserves_other_project_and_refuses_concurrent_access() {
        let dir = tempfile::tempdir().unwrap();
        let locker = db(&dir);
        let other = uuid::Uuid::new_v4().to_string();
        locker.seed_fixture("");
        locker.seed_fixture(&other);
        let busy = locker.access_lock.lock().unwrap();
        assert!(locker.lock_current("").is_err());
        assert!(locker.guard("").is_ok());
        drop(busy);
        locker.lock_current("").unwrap();
        locker.lock_current("").unwrap();
        assert!(locker.guard("").is_err());
        assert!(locker.guard(&other).is_ok());
    }
    #[test]
    fn recovery_preserves_master_and_rotates_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let l = db(&dir);
        let fresh = || uuid::Uuid::new_v4().to_string();
        let (first, changed, reset, other) = (fresh(), fresh(), fresh(), fresh());
        let token = l
            .access("", &first, true, None, false)
            .unwrap()
            .recovery
            .unwrap();
        let other_token = l
            .access(&other, &first, true, Some("隔离项目"), false)
            .unwrap()
            .recovery
            .unwrap();
        let key = l.key("").unwrap();
        let value = fresh();
        let c = l.repo.open().unwrap();
        store(&c, "", DB, "x", key.as_ref(), value.as_bytes()).unwrap();
        let draft = seal(key.as_ref(), "draft", value.as_bytes()).unwrap();
        l.change_password("", &first, &changed).unwrap();
        drop(l);
        let l = db(&dir);
        assert!(l.rewrap("", &other_token, &reset, true).is_err());
        assert!(l.rewrap(&other, &token, &reset, true).is_err());
        assert!(l.rewrap("", "invalid", &reset, true).is_err());
        assert!(l.rewrap("", &token, "short", true).is_err());
        c.execute_batch("CREATE TRIGGER fail_rotate BEFORE UPDATE ON dh_project_recovery BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(l.rewrap("", &token, &reset, true).is_err());
        assert!(l.key("").is_err());
        assert!(unlock_key(&c, "", &changed).is_ok());
        c.execute_batch("DROP TRIGGER fail_rotate").unwrap();
        let next = l.rewrap("", &token, &reset, true).unwrap().unwrap();
        assert!(next != token);
        assert!(l.key("").unwrap().as_ref() == key.as_ref());
        assert!(l.key(&other).is_err());
        drop(l);
        let l = db(&dir);
        assert!(l.rewrap("", &token, &first, true).is_err());
        assert!(l.access("", &changed, false, None, false).is_err());
        assert!(l.key("").is_err());
        assert!(l
            .access("", &reset, false, None, false)
            .unwrap()
            .recovery
            .is_none());
        let master = l.key("").unwrap();
        assert!(read(&c, "", DB, "x", master.as_ref()).unwrap() == value.as_bytes());
        assert!(open(master.as_ref(), "draft", draft).unwrap() == value.as_bytes());
        let bytes = std::fs::read(&l.repo.0).unwrap();
        for text in [&token, &next, &first, &changed, &reset, &value] {
            assert!(!bytes.windows(text.len()).any(|w| w == text.as_bytes()));
        }
        assert!(l.rewrap("", &next, &first, true).is_ok());
    }

    #[test]
    fn legacy_recovery_requires_password_and_explicit_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let l = db(&dir);
        let old = uuid::Uuid::new_v4().to_string();
        let new = uuid::Uuid::new_v4().to_string();
        let c = l.repo.open().unwrap();
        let (salt, wrapped) = wrap_key("", &old, &Zeroizing::new(random::<32>().unwrap())).unwrap();
        c.execute(
            "INSERT INTO dh_project_key(project_id,salt,wrapped) VALUES('',?1,?2)",
            params![salt, wrapped],
        )
        .unwrap();
        assert!(l.rewrap("", "missing", &new, true).is_err());
        assert!(l.issue_recovery("", &new, false).is_err());
        let first = l.issue_recovery("", &old, false).unwrap();
        assert!(l.issue_recovery("", &old, false).is_err());
        assert!(l.issue_recovery("", &new, true).is_err());
        let token = l.issue_recovery("", &old, true).unwrap();
        assert!(l.rewrap("", &first, &new, true).is_err());
        c.execute(
            "UPDATE dh_project_recovery SET binding=zeroblob(32) WHERE project_id=''",
            [],
        )
        .unwrap();
        assert!(l.rewrap("", &token, &new, true).is_err());
        assert!(l.key("").is_err());
        assert!(l.access("", &old, false, None, false).is_ok());
    }
    #[test]
    fn restart_isolation_and_tamper() {
        let dir = tempfile::tempdir().unwrap();
        let pass = uuid::Uuid::new_v4().to_string();
        let l = db(&dir);
        assert!(l.access("", "short", true, None, false).is_err());
        l.access("", &pass, true, None, false).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        l.access(&id, &pass, true, Some("项目甲"), false).unwrap();
        let k = l.key("").unwrap();
        let other = l.key(&id).unwrap();
        assert!(k.as_ref() != other.as_ref());
        let c = l.repo.open().unwrap();
        let value = uuid::Uuid::new_v4().to_string();
        store(&c, "", DB, "x", k.as_ref(), value.as_bytes()).unwrap();
        assert!(read(&c, "", DB, "x", other.as_ref()).is_err());
        assert!(read(&c, &id, DB, "x", other.as_ref()).is_err());
        drop(l);
        let l = db(&dir);
        assert!(l.key("").is_err());
        assert!(l
            .access("", "wrong-project-password", false, None, false)
            .is_err());
        assert!(l.key("").is_err());
        assert!(l.access("", &pass, true, None, false).is_err());
        l.access("", &pass, false, None, false).unwrap();
        assert!(l.key(&id).is_err());
        assert!(read(&c, "", DB, "x", l.key("").unwrap().as_ref()).unwrap() == value.as_bytes());
        let bytes = std::fs::read(&l.repo.0).unwrap();
        for text in [&pass, &value] {
            assert!(!bytes.windows(text.len()).any(|s| s == text.as_bytes()));
        }
        c.execute("UPDATE dh_project_secret SET reference='y'", [])
            .unwrap();
        assert!(read(&c, "", DB, "y", k.as_ref()).is_err());
    }
    #[test]
    fn legacy_prompt_uses_metadata_and_import_requires_live_key() {
        let d = tempfile::tempdir().unwrap();
        let l = db(&d);
        let c = l.repo.open().unwrap();
        assert!(legacy_candidates(&c, "", false).unwrap().is_empty());
        c.execute_batch(
            "INSERT INTO dh_connection(id,profile,remembered) VALUES
            ('old','{}',1),('forgotten','{}',1),('other','{}',1),('temp','{}',0);
            INSERT INTO dh_ops_link(connection_id,project_id) VALUES('other','second');
            INSERT INTO dh_project_secret(project_id,service,reference,deleted,user_deleted)
              VALUES('','dev.datahub.desktop','forgotten',1,1);
            INSERT INTO dh_ops_asset(id,project_id,profile,key_ref)
              VALUES('host','','{\"kind\":\"ssh\"}','key');",
        )
        .unwrap();
        assert_eq!(legacy_candidates(&c, "", false).unwrap().len(), 2);
        assert!(l.import_unlocked("", |_, _| panic!("已锁定")).is_err());
        l.seed_fixture("");
        let reader = |_: &str, id: &str| match id {
            "old" => Ok(vec![7]),
            "key" => Err(credentials::Error::Access),
            "master-v1" => Err(credentials::Error::Missing),
            _ => panic!("无关或已取消记住的凭据"),
        };
        assert!(l.import_unlocked("", reader).is_err());
        assert_eq!(legacy_candidates(&c, "", false).unwrap().len(), 2);
        assert_eq!(
            l.import_unlocked("", |service, id| {
                if id == "key" {
                    Ok(vec![8])
                } else {
                    reader(service, id)
                }
            })
            .unwrap(),
            2
        );
        assert!(legacy_candidates(&c, "", false).unwrap().is_empty());
        assert_eq!(
            read(&c, "", DB, "old", l.key("").unwrap().as_ref()).unwrap(),
            vec![7]
        );
        l.lock_current("").unwrap();
        assert!(l.import_unlocked("", |_, _| panic!("已重新锁定")).is_err());
    }
    #[test]
    fn partial_legacy_retry_preserves_success() {
        let d = tempfile::tempdir().unwrap();
        let l = db(&d);
        l.seed_fixture("");
        l.repo.open().unwrap().execute_batch(r#"INSERT INTO dh_connection(id,profile,remembered) VALUES('a','{"name":"A"}',1),('b','{"name":"B"}',1)"#).unwrap();
        let result = l
            .import_report("", None, |_, id| match id {
                "a" => Ok(vec![1]),
                "b" => Err(credentials::Error::Access),
                _ => Err(credentials::Error::Missing),
            })
            .unwrap();
        assert_eq!(result[0]["status"], "已导入");
        assert_eq!(result[1]["status"], "授权失败");
        assert_eq!(result[2]["status"], "未找到");
        let retry = l
            .import_report("", Some("b"), |_, id| {
                assert_eq!(id, "b");
                Ok(vec![2])
            })
            .unwrap();
        assert_eq!(retry.len(), 1);
        assert!(legacy_candidates(&l.repo.open().unwrap(), "", false)
            .unwrap()
            .is_empty());
    }
    #[test]
    fn import_is_scoped_and_preserves_current_secret() {
        let d = tempfile::tempdir().unwrap();
        let l = db(&d);
        let mut db = l.repo.open().unwrap();
        db.execute_batch("INSERT INTO dh_connection(id,profile,remembered) VALUES('local','{}',1),('other','{}',1),('temporary','{}',0); INSERT INTO dh_ops_link(connection_id,project_id) VALUES('other','second');").unwrap();
        let k = random::<32>().unwrap();
        {
            let tx = db.transaction().unwrap();
            assert!(import(&tx, "", &k, |_, id| if id == "local" {
                Ok(vec![1])
            } else {
                Err(credentials::Error::Access)
            })
            .is_err());
        }
        assert!(read(&db, "", DB, "local", &k).is_err());
        assert_eq!(
            import(&db, "", &k, |_, id| {
                assert!(matches!(id, "local" | "master-v1"));
                Ok(vec![42; 32])
            })
            .unwrap(),
            2
        );
        assert_eq!(
            import(&db, "", &k, |_, _| panic!("不可再次读取旧凭据")).unwrap(),
            0
        );
        assert!(read(&db, "", DB, "local", &k).unwrap() == vec![42; 32]);
        assert!(read(&db, "", DB, "other", &k).is_err());
    }
    #[test]
    fn password_change_keeps_project_key_and_archived_data() {
        let d = tempfile::tempdir().unwrap();
        let l = db(&d);
        let p = uuid::Uuid::new_v4().to_string();
        let old = uuid::Uuid::new_v4().to_string();
        let new = uuid::Uuid::new_v4().to_string();
        l.access(&p, &old, true, Some("初始项目"), false).unwrap();
        let key = l.key(&p).unwrap();
        let snapshot = seal(key.as_ref(), "opshub-workspace-v2/fixture", b"draft").unwrap();
        let c = l.repo.open().unwrap();
        store(&c, &p, LEGACY, "master-v1", key.as_ref(), b"backup").unwrap();
        assert!(l.change_password(&p, &new, &old).is_err());
        assert!(l.change_password(&p, &old, "short").is_err());
        l.change_password(&p, &old, &new).unwrap();
        l.repo.save_project(&p, "已改名", false).unwrap();
        assert!(l.repo.archive_project("", false).is_err());
        l.archive(&p, false).unwrap();
        assert!(l.guard(&p).is_err());
        assert!(l.repo.ops_inventory().unwrap()["projects"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(
            l.repo.management("").unwrap()["archived"][0]["name"],
            "已改名"
        );
        assert!(l.access(&p, &new, false, None, false).is_err());
        let l = db(&d);
        l.archive(&p, true).unwrap();
        assert!(l.archive(&p, true).is_err());
        assert!(l.access(&p, &old, false, None, false).is_err());
        l.access(&p, &new, false, None, false).unwrap();
        let key = l.key(&p).unwrap();
        assert_eq!(
            open(key.as_ref(), "opshub-workspace-v2/fixture", snapshot).unwrap(),
            b"draft"
        );
        assert_eq!(
            read(&c, &p, LEGACY, "master-v1", key.as_ref()).unwrap(),
            b"backup"
        );
    }
    #[test]
    fn linked_move_rekeys_both_secrets_or_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let l = db(&dir);
        let repo = &l.repo;
        repo.init_bin().unwrap();
        let dest = uuid::Uuid::new_v4().to_string();
        repo.save_project(&dest, "测试项目", true).unwrap();
        let ssh = uuid::Uuid::from_u128(3).to_string();
        let docker = uuid::Uuid::from_u128(2).to_string();
        let id = uuid::Uuid::from_u128(1).to_string();
        let keyref = uuid::Uuid::new_v4().to_string();
        let c = repo.open().unwrap();
        let route = serde_json::json!({"id":ssh,"project":"","host":"example.invalid","user":"demo","port":22,"fingerprint":"test"});
        let profile = serde_json::json!({"name":"db","env":"dev","tunnel":route,"kind":"mysql","host":"localhost","port":3306,"username":"","database":"","server":"","tls":false});
        c.execute(
            "INSERT INTO dh_connection(id,profile,remembered) VALUES(?1,?2,1)",
            params![id, profile.to_string()],
        )
        .unwrap();
        let host = serde_json::json!({"id":ssh,"kind":"ssh","env":"dev","name":"host","host":"example.invalid","user":"demo","port":22,"ssh":{"remember":true,"mode":"password","fingerprint":"test"}});
        let engine =
            serde_json::json!({"id":docker,"kind":"docker","env":"dev","name":"engine","via":ssh});
        c.execute("INSERT INTO dh_ops_asset(id,project_id,profile,key_ref) VALUES(?1,'',?2,?3),(?4,'',?5,'')",params![ssh,host.to_string(),keyref,docker,engine.to_string()]).unwrap();
        let asset = |id: &str| {
            repo.ops_inventory().unwrap()["assets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap()
                .clone()
        };
        let ids = vec![ssh.clone(), id.clone(), docker.clone()];
        let run = || repo.move_group(&l, &docker, "", &dest, ids.clone(), |_| Ok(()));
        assert!(matches!(run(),Err(e) if e=="PROJECT_LOCKED:"));
        l.seed_fixture("");
        assert!(matches!(run(),Err(e) if e==format!("PROJECT_LOCKED:{dest}")));
        l.seed_fixture(&dest);
        let src_key = l.key("").unwrap();
        let dst_key = l.key(&dest).unwrap();
        store(&c, "", DB, &id, src_key.as_ref(), b"db").unwrap();
        // 按 ID 排序后，最后一项 SSH 的凭据缺失。前两项写入必须一并回滚。
        assert!(matches!(run(),Err(e) if e.contains("原项目凭据")));
        assert_eq!(repo.owner(&id).unwrap(), "");
        assert_eq!(asset(&docker)["project"], "");
        assert_eq!(read(&c, "", DB, &id, src_key.as_ref()).unwrap(), b"db");
        assert!(read(&c, &dest, DB, &id, dst_key.as_ref()).is_err());
        let service = crate::ops::managed::STORE;
        store(&c, "", service, &keyref, src_key.as_ref(), b"ssh").unwrap();
        assert!(repo
            .move_group(&l, &ssh, "", &dest, vec![ssh.clone()], |_| Ok(()))
            .is_err());
        assert!(repo
            .move_group(&l, &ssh, "", &dest, ids.clone(), |_| Err("活动会话".into()))
            .is_err());
        repo.stage("copy", &format!("{id}/test"), b"fixture")
            .unwrap();
        assert!(matches!(run(),Err(e) if e.contains("回收副本")));
        repo.finish("copy", true).unwrap();
        run().unwrap();
        assert!(repo.archive_project(&dest, false).is_err());
        assert_eq!(repo.owner(&id).unwrap(), dest);
        assert_eq!(repo.get(&id).unwrap().0.tunnel.unwrap().project, dest);
        assert_eq!(asset(&docker)["project"], dest);
        assert_eq!(asset(&ssh)["project"], dest);
        assert_eq!(
            repo.management(&dest).unwrap()["saved"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(read(&c, "", DB, &id, src_key.as_ref()).is_err());
        assert!(read(&c, &dest, DB, &id, src_key.as_ref()).is_err());
        assert_eq!(read(&c, &dest, DB, &id, dst_key.as_ref()).unwrap(), b"db");
        assert_eq!(
            read(&c, &dest, service, &keyref, dst_key.as_ref()).unwrap(),
            b"ssh"
        );
        repo.move_group(&l, &id, &dest, "builtin:demo", ids, |_| Ok(()))
            .unwrap();
        assert_eq!(repo.get(&id).unwrap().0.tunnel.unwrap().project, "");
        assert!(repo.forget_secret(&dest, &id).is_err());
        repo.forget_secret("", &id).unwrap();
        repo.forget_secret("", &ssh).unwrap();
        assert!(!repo.get(&id).unwrap().1);
        assert_eq!(asset(&ssh)["ssh"]["remember"], false);
        assert!(read(&c, "", service, &keyref, src_key.as_ref()).is_err());
        assert!(read(&c, "", DB, &id, src_key.as_ref()).is_err());
        repo.archive_project(&dest, false).unwrap();
    }
}
