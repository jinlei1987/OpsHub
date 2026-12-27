//! 项目包的口令只用于本次文件加解密，不携带原项目的主密钥和恢复密钥。
use super::*;
const MAGIC: &[u8] = b"OPSHUB-PROJECT-1\0";
const AAD: &str = "opshub-portable-project-v1";
const INVALID: &str = "项目包格式不正确、口令错误或文件已损坏";
pub(crate) const LIMIT: usize = 16 * 1024 * 1024;
pub(crate) fn encrypt(password: &str, plain: &[u8]) -> Result<Vec<u8>> {
    if plain.len() > LIMIT - 128 {
        return Err("项目包超过 16 MiB".into());
    }
    let salt = random::<16>()?;
    let key = derive(password, &salt)?;
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&salt);
    bytes.extend(seal(key.as_ref(), AAD, plain)?);
    Ok(bytes)
}
pub(crate) fn decrypt(password: &str, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    let data = bytes
        .strip_prefix(MAGIC)
        .filter(|v| v.len() >= 44)
        .ok_or(INVALID)?;
    let (salt, encrypted) = data.split_at(16);
    let key = derive(password, salt).map_err(|_| INVALID)?;
    open(key.as_ref(), AAD, encrypted.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| INVALID.into())
}

pub(crate) struct Secrets<'a> {
    db: &'a Connection,
    project: &'a str,
    key: &'a [u8],
}
impl Secrets<'_> {
    pub fn load(&self, service: &str, id: &str) -> Result<Option<String>> {
        let exists:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM dh_project_secret
           WHERE project_id=?1 AND service=?2 AND reference=?3 AND deleted=0 AND user_deleted=0 AND payload IS NOT NULL)",
           params![self.project,service,id],|r|r.get(0)).map_err(|_|FAIL)?;
        if !exists {
            return Ok(None);
        }
        String::from_utf8(read(self.db, self.project, service, id, self.key)?)
            .map(Some)
            .map_err(|_| FAIL.into())
    }
    pub fn save(&self, service: &str, id: &str, value: &str) -> Result<()> {
        store(
            self.db,
            self.project,
            service,
            id,
            self.key,
            value.as_bytes(),
        )
    }
}
impl Locker {
    pub(crate) fn export<T>(
        &self,
        project: &str,
        password: Option<&str>,
        work: impl FnOnce(&Connection, Option<Secrets>) -> Result<T>,
    ) -> Result<T> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        self.guard(project)?;
        let mut db = self.repo.open()?;
        let tx = db.transaction().map_err(|_| FAIL)?;
        let key = password
            .map(|pass| unlock_key(&tx, project, pass).map(|v| v.0))
            .transpose()?;
        work(
            &tx,
            key.as_ref().map(|key| Secrets {
                db: &tx,
                project,
                key: key.as_ref(),
            }),
        )
    }
    pub(crate) fn import_new(
        &self,
        project: &str,
        name: &str,
        password: &str,
        work: impl FnOnce(&Connection, Secrets) -> Result<()>,
    ) -> Result<String> {
        self.access_with(project, password, true, Some(name), false, |db, key| {
            work(db, Secrets { db, project, key })
        })?
        .recovery
        .ok_or(FAIL.into())
    }
}
