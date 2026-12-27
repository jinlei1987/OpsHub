//! 恢复密钥只交付给用户。SQLite 仅保存主密钥的第二份加密封装及其与当前密码封装的绑定。
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::hmac;

const INVALID: &str = "恢复密钥无效或已更换，请核对项目和密钥";
const CHANGED: &str = "项目密码或恢复密钥已变化，请重新打开";
const PREFIX: &str = "OH1-";

fn binding_key(key: &Key) -> hmac::Key {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key.as_ref());
    hmac::Key::new(
        hmac::HMAC_SHA256,
        hmac::sign(&k, b"opshub-recovery-binding-v1").as_ref(),
    )
}

fn restore(p: &str, token: &str, data: Vec<u8>) -> Result<Key> {
    let encoded = token
        .trim()
        .strip_prefix(PREFIX)
        .filter(|v| v.len() == 43)
        .ok_or(INVALID)?;
    let mut raw = Zeroizing::new([0; 32]);
    if URL_SAFE_NO_PAD
        .decode_slice(encoded, raw.as_mut())
        .map_err(|_| INVALID)?
        != 32
    {
        return Err(INVALID.into());
    }
    let plain = Zeroizing::new(
        open(raw.as_ref(), &format!("opshub-recovery-v1/{p}"), data).map_err(|_| INVALID)?,
    );
    Ok(Zeroizing::new(
        plain.as_slice().try_into().map_err(|_| FAIL)?,
    ))
}

pub(super) fn issue(
    db: &Connection,
    p: &str,
    key: &Key,
    wrapped: &[u8],
    replace: bool,
) -> Result<String> {
    let raw = Zeroizing::new(random::<32>()?);
    let mut token = Zeroizing::new(String::from(PREFIX));
    URL_SAFE_NO_PAD.encode_string(raw.as_ref(), &mut token);
    let data = seal(
        raw.as_ref(),
        &format!("opshub-recovery-v1/{p}"),
        key.as_ref(),
    )?;
    let tag = hmac::sign(&binding_key(key), wrapped);
    let sql = if replace {
        "UPDATE dh_project_recovery SET payload=?2,binding=?3,updated_at=CURRENT_TIMESTAMP
         WHERE project_id=?1 AND deleted=0 AND user_deleted=0"
    } else {
        "INSERT INTO dh_project_recovery(project_id,payload,binding) VALUES(?1,?2,?3)"
    };
    if db
        .execute(sql, params![p, data, tag.as_ref()])
        .map_err(|_| CHANGED)?
        != 1
    {
        return Err(CHANGED.into());
    }
    // 提交前用交付格式回读，避免产生不可用的恢复密钥。
    if recover_key(db, p, &token)?.0.as_ref() != key.as_ref() {
        return Err(FAIL.into());
    }
    Ok(std::mem::take(&mut *token))
}

fn recover_key(db: &Connection, p: &str, token: &str) -> Result<(Key, Vec<u8>)> {
    let sql = "SELECT r.payload,r.binding,k.wrapped FROM dh_project_recovery r
         JOIN dh_project_key k ON r.project_id=k.project_id
         WHERE r.project_id=?1 AND r.deleted=0 AND r.user_deleted=0 AND k.deleted=0 AND k.user_deleted=0";
    let (payload, binding, wrapped): (Vec<u8>, Vec<u8>, Vec<u8>) = db
        .query_row(sql, [p], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(|_| FAIL)?
        .ok_or("此项目未设置恢复密钥")?;
    let key = restore(p, token, payload)?;
    hmac::verify(&binding_key(&key), &wrapped, &binding).map_err(|_| FAIL)?;
    Ok((key, wrapped))
}

impl Locker {
    pub(super) fn issue_recovery(&self, p: &str, password: &str, replace: bool) -> Result<String> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        if !p.is_empty() {
            self.repo.require_existing(p)?;
        }
        let mut db = self.repo.open()?;
        let tx = db.transaction().map_err(|_| FAIL)?;
        let (key, wrapped) = unlock_key(&tx, p, password)?;
        let token = issue(&tx, p, &key, &wrapped, replace)?;
        tx.commit().map_err(|_| FAIL)?;
        Ok(token)
    }

    // 改密、重置都只重新封装同一把主密钥。密码与恢复密钥必须同时生效或同时回退。
    pub(super) fn rewrap(
        &self,
        p: &str,
        proof: &str,
        new: &str,
        reset: bool,
    ) -> Result<Option<String>> {
        let _lock = self.access_lock.lock().map_err(|_| FAIL)?;
        if !p.is_empty() {
            self.repo.require_existing(p)?;
        }
        let mut db = self.repo.open()?;
        let tx = db.transaction().map_err(|_| FAIL)?;
        let (key, wrapped) = if reset {
            recover_key(&tx, p, proof)?
        } else {
            unlock_key(&tx, p, proof)?
        };
        if proof == new {
            return Err("新密码不能与原密码或恢复密钥相同".into());
        }
        let (salt, next) = wrap_key(p, new, &key)?;
        let updated = tx
            .execute(
                "UPDATE dh_project_key SET salt=?2,wrapped=?3,updated_at=CURRENT_TIMESTAMP
             WHERE project_id=?1 AND wrapped=?4 AND deleted=0 AND user_deleted=0",
                params![p, salt, next, wrapped],
            )
            .map_err(|_| FAIL)?;
        if updated != 1 {
            return Err(CHANGED.into());
        }
        let token = if reset {
            Some(issue(&tx, p, &key, &next, true)?)
        } else {
            let tag = hmac::sign(&binding_key(&key), &next);
            tx.execute(
                "UPDATE dh_project_recovery SET binding=?2,updated_at=CURRENT_TIMESTAMP
                WHERE project_id=?1 AND deleted=0 AND user_deleted=0",
                params![p, tag.as_ref()],
            )
            .map_err(|_| FAIL)?;
            None
        };
        tx.commit().map_err(|_| FAIL)?;
        self.keys.lock().map_err(|_| FAIL)?.insert(p.into(), key);
        Ok(token)
    }
}

#[tauri::command]
pub async fn project_recovery_issue(
    project: String,
    password: String,
    replace: bool,
) -> Result<String> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let p = scope(&project);
        let result = live()?.issue_recovery(p, &password, replace);
        crate::audit(
            if replace {
                "project_recovery_rotate"
            } else {
                "project_recovery_issue"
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
pub async fn project_reset_password(
    project: String,
    recovery: String,
    new: String,
) -> Result<String> {
    let recovery = Zeroizing::new(recovery);
    let new = Zeroizing::new(new);
    tauri::async_runtime::spawn_blocking(move || {
        let p = scope(&project);
        let result = live()?
            .rewrap(p, &recovery, &new, true)
            .and_then(|v| v.ok_or(FAIL.into()));
        crate::audit(
            "project_reset_password",
            uuid::Uuid::parse_str(p).unwrap_or_default(),
            result.is_ok(),
        );
        result
    })
    .await
    .map_err(|_| FAIL)?
}
