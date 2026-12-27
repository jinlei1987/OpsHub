// 操作记录独立于工作区快照。只记录操作类型和标识，避免回滚工作区时一起回滚审计。
use crate::{bin_store::now, project_keys, repository::Repository};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::OnceLock};
use uuid::Uuid;
static LOG: OnceLock<Log> = OnceLock::new();
struct Log {
    repo: Repository,
    file: PathBuf,
}
const FAIL: &str = "本机审计记录不可用";
const LOCAL: &str = "local-system";

impl Log {
    fn init(repo: &Repository) -> rusqlite::Result<Self> {
        let file = repo.0.with_file_name("audit.sqlite");
        Connection::open(&file)?.execute_batch("CREATE TABLE IF NOT EXISTS dh_audit(
 id TEXT PRIMARY KEY, project_id TEXT NOT NULL,action TEXT NOT NULL,target TEXT NOT NULL,
 success INTEGER NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,
 deleted INTEGER NOT NULL DEFAULT 0,user_deleted INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX IF NOT EXISTS dh_audit_project ON dh_audit(project_id,deleted,user_deleted,created_at DESC);
 CREATE INDEX IF NOT EXISTS dh_audit_target ON dh_audit(project_id,target,created_at DESC);")?;
        Ok(Self {
            repo: Repository(repo.0.clone()),
            file,
        })
    }
    fn record(&self, action: &str, target: Uuid, success: bool) -> Result<(), String> {
        let target = target.to_string();
        let scope = if action.starts_with("workspace_")
            || action.starts_with("driver_")
            || action == "backup_schedule_check"
        {
            LOCAL.to_string()
        } else if action.starts_with("project_") && target == Uuid::nil().to_string() {
            String::new()
        } else {
            // 按记录发生时的归属隔离，移动资源不改变历史可见范围。
            let project=self.repo.open()?.query_row("SELECT project_id FROM dh_ops_asset WHERE id=?1
 UNION ALL SELECT id FROM dh_ops_project WHERE id=?1
 UNION ALL SELECT coalesce(l.project_id,'') FROM dh_connection c LEFT JOIN dh_ops_link l ON c.id=l.connection_id WHERE c.id=?1
 UNION ALL SELECT coalesce(l.project_id,'') FROM dh_recycle r LEFT JOIN dh_ops_link l ON substr(r.connection_id,1,36)=l.connection_id WHERE r.id=?1 LIMIT 1",[&target],|r|r.get::<_,String>(0)).optional().map_err(|_|FAIL)?;
            let Some(p) = project else { return Ok(()) };
            p
        };
        let db = Connection::open(&self.file).map_err(|_| FAIL)?;
        db.execute("INSERT INTO dh_audit(id,project_id,action,target,success,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?6)",params![Uuid::new_v4().to_string(),scope,action,target,success,now()]).map_err(|_|FAIL)?;
        Ok(())
    }
    fn list(
        &self,
        project: &str,
        success: Option<bool>,
        term: &str,
        page: u32,
    ) -> Result<Value, String> {
        if term.len() > 128 || page > 100000 {
            return Err("筛选参数无效".into());
        }
        let db = Connection::open(&self.file).map_err(|_| FAIL)?;
        let mut stmt=db.prepare("SELECT created_at,action,target,success FROM dh_audit WHERE project_id=?1 AND deleted=0 AND user_deleted=0
 AND (?2 IS NULL OR success=?2) AND (?3='' OR instr(lower(action),lower(?3))>0 OR instr(target,lower(?3))>0)
 ORDER BY created_at DESC,rowid DESC LIMIT 51 OFFSET ?4").map_err(|_|FAIL)?;
        let rows=stmt.query_map(params![project,success,term,page*50],|r|Ok(json!({"time":r.get::<_,i64>(0)?,"action":r.get::<_,String>(1)?,"target":r.get::<_,String>(2)?,"success":r.get::<_,bool>(3)?}))).map_err(|_|FAIL)?;
        let mut items = rows
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| FAIL)?;
        let more = items.len() > 50;
        items.truncate(50);
        Ok(json!({"rows":items,"more":more}))
    }
}
pub fn init(db: &Repository) -> rusqlite::Result<()> {
    let _ = LOG.set(Log::init(db)?);
    Ok(())
}
pub fn action_type(action: &str) -> &str {
    let key = action.split_whitespace().next().unwrap_or_default();
    if key.len() > 80
        || key.is_empty()
        || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return "unknown";
    }
    if let Some((prefix, suffix)) = key.rsplit_once('_') {
        if prefix.starts_with("docker_")
            && (suffix.is_empty()
                || suffix.len() == 12 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return prefix;
        }
    }
    key
}
pub fn append(action: &str, target: Uuid, success: bool) {
    if LOG
        .get()
        .is_some_and(|log| log.record(action, target, success).is_err())
    {
        eprintln!(
            "[error] actor=local request={} action=audit_write target={target}",
            Uuid::new_v4()
        )
    }
}
#[tauri::command]
pub fn audit_history(
    project: String,
    system: bool,
    success: Option<bool>,
    term: String,
    page: u32,
) -> Result<Value, String> {
    if !project.is_empty() {
        Uuid::parse_str(&project).map_err(|_| FAIL)?;
    }
    project_keys::guard(&project)?;
    LOG.get().ok_or(FAIL)?.list(
        if system { LOCAL } else { &project },
        success,
        term.trim(),
        page,
    )
}

#[test]
fn history_scopes_and_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repository(tmp.path().join("db"));
    repo.init().unwrap();
    repo.init_ops().unwrap();
    repo.init_bin().unwrap();
    let id = Uuid::new_v4();
    repo.open()
        .unwrap()
        .execute(
            "INSERT INTO dh_ops_asset(id,project_id,profile,key_ref) VALUES(?1,'one','{}','')",
            [id.to_string()],
        )
        .unwrap();
    let log = Log::init(&repo).unwrap();
    assert_eq!(
        action_type("ssh_service_stop unit=private"),
        "ssh_service_stop"
    );
    assert_eq!(action_type("docker_start_012345678abc"), "docker_start");
    for i in 0..52 {
        log.record("ssh_command", id, i != 0).unwrap()
    }
    repo.open()
        .unwrap()
        .execute("UPDATE dh_ops_asset SET project_id='two'", [])
        .unwrap();
    let log = Log::init(&repo).unwrap();
    assert_eq!(log.list("one", None, "SSH", 0).unwrap()["more"], true);
    assert_eq!(
        log.list("one", Some(false), "", 0).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        log.list("one", None, "", 1).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(log.list("two", None, "", 0).unwrap()["rows"], json!([]));
}
