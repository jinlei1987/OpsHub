// 文件路径只通过项目密钥保存。WebView 只接收文件名和记录 ID。
use super::*;
use crate::{bin_store::now, project_keys as keys, scope::root};
use rusqlite::params;
use std::path::Path;
use tokio::io::AsyncReadExt;
const STORE: &str = "opshub.backup.artifact";
const FAIL: &str = "无法核对备份文件或本机记录";
async fn fingerprint(path: &Path) -> Result<(i64, String)> {
    if !tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| FAIL)?
        .is_file()
        || path.canonicalize().map_err(|_| FAIL)? != path
    {
        return Err(FAIL.into());
    }
    let mut f = tokio::fs::File::open(path).await.map_err(|_| FAIL)?;
    let mut h = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 131072];
    let mut size = 0;
    loop {
        let n = f.read(&mut buf).await.map_err(|_| FAIL)?;
        if n == 0 {
            break;
        }
        size += n as i64;
        h.update(&buf[..n]);
    }
    if size == 0 {
        return Err(FAIL.into());
    }
    Ok((size, format!("{:?}", h.finish())))
}
pub(super) fn record(
    s: &Service,
    project: &str,
    id: &str,
    scheduled: bool,
    info: Option<(&Path, i64, String)>,
) -> Result<()> {
    let mut conn = s.db.open()?;
    let tx = conn.transaction().map_err(|_| FAIL)?;
    let uid = Uuid::new_v4().to_string();
    let size = if let Some((path, size, hash)) = info {
        keys::put(
            &tx,
            project,
            STORE,
            &uid,
            &serde_json::to_vec(&(path, hash)).map_err(|_| FAIL)?,
        )?;
        Some(size)
    } else {
        None
    };
    tx.execute("INSERT INTO dh_backup_file(id,project_id,connection_id,scheduled,size,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?6)",params![uid,project,id,scheduled,size,now()]).map_err(|_|FAIL)?;
    tx.commit().map_err(|_| FAIL.into())
}
pub(super) async fn publish(s: &Service, r: &Request, out: &Output, scheduled: bool) -> Result<()> {
    let project = s.db.owner(root(&r.id))?;
    let path = out
        .destination
        .parent()
        .ok_or(FAIL)?
        .canonicalize()
        .map_err(|_| FAIL)?
        .join(out.destination.file_name().ok_or(FAIL)?);
    let (size, hash) = fingerprint(&out.temp.canonicalize().map_err(|_| FAIL)?).await?;
    keys::guard(&project)?;
    out.publish()?;
    record(s, &project, &r.id, scheduled, Some((&path, size, hash)))
        .map_err(|_| "文件已生成，但登记失败，请手动核对文件".into())
}
fn file(project: &str, uid: &str) -> Result<(PathBuf, String)> {
    serde_json::from_slice(&keys::get(project, STORE, uid)?).map_err(|_| FAIL.into())
}
fn entries(s: &Service, project: &str, id: &str) -> Result<Vec<Value>> {
    let db = s.db.open()?;
    let mut stmt=db.prepare("SELECT id,created_at,size,scheduled FROM dh_backup_file WHERE project_id=?1 AND connection_id=?2 AND deleted=0 AND user_deleted=0 ORDER BY created_at DESC,rowid DESC LIMIT 200").map_err(|_|FAIL)?;
    let rows = stmt
        .query_map(params![project, id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })
        .map_err(|_| FAIL)?;
    let mut out = vec![];
    for row in rows {
        let (uid, time, size, scheduled) = row.map_err(|_| FAIL)?;
        let name = size
            .and_then(|_| file(project, &uid).ok())
            .and_then(|(p, _)| p.file_name().map(|v| v.to_string_lossy().into_owned()));
        out.push(json!({"uid":uid,"time":time,"size":size,"scheduled":scheduled,"name":name}));
    }
    Ok(out)
}
// 列表按完成时间倒序，失败和手动备份均不能冲抵最低保留份数。
fn eligible(rows: &[Value], row: &Value, keep: usize, id: &str, path: &Path) -> bool {
    rows.iter()
        .filter(|r| r["scheduled"] == true && r["size"].is_number())
        .skip(keep)
        .any(|r| r == row)
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            n.starts_with(&format!("opshub-{}-", root(id))) && n.ends_with(".opsbak")
        })
}
#[tauri::command]
pub async fn backup_history(
    service: State<'_, Service>,
    id: String,
    action: String,
    uid: Option<String>,
    keep: Option<usize>,
) -> Result<Value> {
    let project = service.db.owner(root(&id))?;
    keys::guard(&project)?;
    let p = service.db.scoped(&id)?.0;
    let rows = entries(&service, &project, &id)?;
    if action == "list" {
        return Ok(json!(rows));
    }
    let uid = uid.ok_or(INVALID)?;
    let row = rows.iter().find(|r| r["uid"] == uid).ok_or(STALE)?;
    let (path, hash) = file(&project, &uid)?;
    if action == "cleanup" {
        let keep = keep
            .filter(|n| [1, 3, 7, 14, 30].contains(n))
            .ok_or(INVALID)?;
        if !eligible(&rows, row, keep, &id, &path) {
            return Err(STALE.into());
        }
        confirm(format!(
            "{} · {} / {}\n永久移除此定时备份文件？\n{}",
            p.env,
            p.name,
            p.database,
            path.display()
        ))
        .await?;
    } else if action != "verify" {
        return Err(INVALID.into());
    }
    let result = async {
        let (size, actual) = fingerprint(&path).await?;
        if hash != actual || row["size"] != size {
            return Err("文件完整性校验失败，停止操作".to_string());
        }
        keys::guard(&project)?;
        if service.db.owner(root(&id))? != project || json!(service.db.scoped(&id)?.0) != json!(p) {
            return Err(STALE.into());
        }
        if action == "cleanup" {
            let mut db = service.db.open()?;
            let tx = db.transaction().map_err(|_| FAIL)?;
            let changed = tx
                .execute(
                    "UPDATE dh_backup_file SET deleted=1,user_deleted=1,updated_at=?1
                 WHERE id=?2 AND project_id=?3 AND connection_id=?4 AND scheduled=1
                   AND deleted=0 AND user_deleted=0",
                    params![now(), uid, project, id],
                )
                .map_err(|_| FAIL)?;
            if changed != 1 {
                return Err(STALE.into());
            }
            keys::remove(&tx, &project, STORE, &uid)?;
            std::fs::remove_file(path).map_err(|_| FAIL)?;
            tx.commit()
                .map_err(|_| "文件已清理，记录更新失败，请刷新核对")?;
        }
        Ok(Value::Null)
    }
    .await;
    crate::audit(
        &format!("backup_{action}"),
        Uuid::parse_str(root(&id)).map_err(|_| INVALID)?,
        result.is_ok(),
    );
    result
}
#[tokio::test]
async fn detects_modified_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("fixture");
    std::fs::write(&path, b"abc").unwrap();
    let a = fingerprint(&path).await.unwrap();
    std::fs::write(&path, b"xyz").unwrap();
    assert_ne!(a, fingerprint(&path).await.unwrap());
}

#[test]
fn retention_protects_latest_and_unscheduled() {
    let rows = [
        json!({"uid":"a","scheduled":true,"size":null}),
        json!({"uid":"b","scheduled":false,"size":52}),
        json!({"uid":"c","scheduled":true,"size":31}),
        json!({"uid":"d","scheduled":true,"size":43}),
    ];
    let path = Path::new("opshub-fixture-1-test.opsbak");
    for row in &rows[..3] {
        assert!(!eligible(&rows, row, 1, "fixture", path));
    }
    assert!(eligible(&rows, &rows[3], 1, "fixture", path));
    assert!(!eligible(&rows, &rows[3], 3, "fixture", path));
    assert!(!eligible(&rows, &rows[3], 1, "other", path));
}
