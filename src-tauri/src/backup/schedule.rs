use super::*;
use crate::{bin_store::now, project_keys as keys, repository::Repository, scope::root};
use rusqlite::{params, OptionalExtension};
use tauri::Manager;
use zeroize::Zeroizing;

const SERVICE: &str = "opshub.backup.schedule";
const FAIL: &str = "无法读写本机备份计划";
const ACTIVE: &str = "备份任务正在执行，请稍后再试";

impl Repository {
    pub(crate) fn check_schedule(tx: &rusqlite::Connection, id: &str) -> Result<()> {
        // 子库与模式沿用 parent/database/schema，迁移父连接前需要先处理所有子计划。
        let active: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM dh_backup_schedule
    WHERE (connection_id=?1 OR (connection_id>=?1||'/' AND connection_id<?1||'0'))
    AND deleted=0 AND user_deleted=0)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| FAIL)?;
        if active {
            return Err("此连接或子库有定时备份，请先保管口令并在备份与恢复中停用计划".into());
        }
        Ok(())
    }
    pub fn init_schedule(&self) -> rusqlite::Result<()> {
        rusqlite::Connection::open(&self.0)?.execute_batch("CREATE TABLE IF NOT EXISTS dh_backup_file(
 id TEXT PRIMARY KEY, project_id TEXT NOT NULL, connection_id TEXT NOT NULL,scheduled INTEGER NOT NULL,size INTEGER,
 created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,deleted INTEGER NOT NULL DEFAULT 0,user_deleted INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX IF NOT EXISTS dh_backup_files ON dh_backup_file(project_id,connection_id,deleted,user_deleted,created_at DESC);
 CREATE TABLE IF NOT EXISTS dh_backup_schedule(
 project_id TEXT NOT NULL, connection_id TEXT NOT NULL, interval_hours INTEGER NOT NULL,
 next_run INTEGER NOT NULL, last_run INTEGER, result INTEGER, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, deleted INTEGER NOT NULL DEFAULT 0,user_deleted INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(project_id,connection_id));
 CREATE INDEX IF NOT EXISTS dh_backup_due ON dh_backup_schedule(deleted,user_deleted,next_run);
 CREATE INDEX IF NOT EXISTS dh_backup_target ON dh_backup_schedule(connection_id,deleted,user_deleted);")
    }
    fn due(&self, at: i64) -> Result<Vec<(String, String)>> {
        let conn = self.open()?;
        let mut stmt=conn.prepare("SELECT project_id,connection_id FROM dh_backup_schedule WHERE deleted=0 AND user_deleted=0 AND next_run<=?1 ORDER BY next_run").map_err(|_|FAIL)?;
        let rows = stmt
            .query_map([at], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|_| FAIL)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|_| FAIL.into())
    }
    fn status(&self, project: &str, id: &str) -> Result<Value> {
        self.open()?.query_row("SELECT interval_hours,next_run,last_run,result FROM dh_backup_schedule WHERE project_id=?1 AND connection_id=?2 AND deleted=0 AND user_deleted=0",params![project,id],|r|Ok(json!({"hours":r.get::<_,i64>(0)?,"next":r.get::<_,i64>(1)?,"last":r.get::<_,Option<i64>>(2)?,"success":r.get::<_,Option<bool>>(3)?}))).optional().map(|x|x.unwrap_or(Value::Null)).map_err(|_|FAIL.into())
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Config {
    directory: PathBuf,
    passphrase: String,
    profile: Value,
}
fn config(project: &str, id: &str) -> Result<Config> {
    let raw = Zeroizing::new(keys::get(project, SERVICE, id)?);
    serde_json::from_slice(&raw).map_err(|_| FAIL.into())
}

#[tauri::command]
pub async fn backup_schedule(
    service: State<'_, Service>,
    jobs: State<'_, Jobs>,
    id: String,
    action: String,
    hours: Option<i64>,
    passphrase: Option<String>,
) -> Result<Value> {
    let target = Uuid::parse_str(root(&id)).map_err(|_| INVALID)?;
    let db = &service.db;
    let project = db.owner(root(&id))?;
    let (profile, _) = db.scoped(&id)?;
    if !matches!(profile.kind.as_str(), "mysql" | "postgres") || profile.database.is_empty() {
        return Err(INVALID.into());
    }
    if action == "status" {
        let mut status = db.status(&project, &id)?;
        if !status.is_null() {
            let cfg = config(&project, &id)?;
            status["directory"] = json!(cfg.directory);
            status["changed"] = json!(cfg.profile != json!(profile));
        }
        return Ok(status);
    }
    let info = format!("{} · {} / {}", profile.env, profile.name, profile.database);
    let change = match action.as_str() {
        "save" => {
            let hours = hours
                .filter(|n| matches!(n, 1 | 6 | 12 | 24 | 168))
                .ok_or(INVALID)?;
            let passphrase = passphrase
                .filter(|v| !v.trim().is_empty() && (8..=256).contains(&v.chars().count()))
                .ok_or(INVALID)?;
            let directory = rfd::AsyncFileDialog::new()
                .set_title("选择定时备份目录")
                .pick_folder()
                .await
                .ok_or(CANCEL)?
                .path()
                .canonicalize()
                .map_err(|_| FAIL)?;
            confirm(format!("为 {info} 保存或替换定时备份计划？解锁期间每 {hours} 小时导出全部普通表到 {}。请定期检查剩余空间。",directory.display())).await?;
            Some((
                hours,
                Config {
                    directory,
                    passphrase,
                    profile: json!(profile),
                },
            ))
        }
        "stop" => {
            confirm(format!("停用 {info} 的定时备份并清除此计划保存的口令？已导出的文件将保留，请自行保存口令。")).await?;
            None
        }
        _ => return Err(INVALID.into()),
    };
    let result = (|| {
        let slot = jobs.active.lock().map_err(|_| ACTIVE)?;
        if slot.is_some() {
            return Err(ACTIVE.into());
        }
        let mut c = db.open()?;
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| FAIL)?;
        if db.owner(root(&id))? != project || json!(db.scoped(&id)?.0) != json!(profile) {
            return Err(STALE.into());
        }
        if let Some((hours, cfg)) = change {
            let raw = Zeroizing::new(serde_json::to_vec(&cfg).map_err(|_| FAIL)?);
            keys::put(&tx, &project, SERVICE, &id, &raw)?;
            tx.execute("INSERT INTO dh_backup_schedule(project_id,connection_id,interval_hours,next_run) VALUES(?1,?2,?3,?4) ON CONFLICT(project_id,connection_id) DO UPDATE SET interval_hours=excluded.interval_hours,next_run=excluded.next_run,last_run=NULL,result=NULL,updated_at=CURRENT_TIMESTAMP,deleted=0,user_deleted=0",params![project,id,hours,now()+hours*3600]).map_err(|_|FAIL)?;
        } else {
            keys::remove(&tx, &project, SERVICE, &id)?;
            tx.execute("UPDATE dh_backup_schedule SET deleted=1,user_deleted=1,updated_at=CURRENT_TIMESTAMP WHERE project_id=?1 AND connection_id=?2",params![project,id]).map_err(|_|FAIL)?;
        }
        tx.commit().map_err(|_| FAIL.to_string())
    })();
    crate::audit(
        if action == "save" {
            "backup_schedule_save"
        } else {
            "backup_schedule_stop"
        },
        target,
        result.is_ok(),
    );
    result.map(|_| Value::Null)
}

async fn perform(s: &Service, jobs: &Jobs, project: &str, id: &str) -> Result<()> {
    let cfg = config(project, id)?;
    if cfg.directory.canonicalize().map_err(|_| FAIL)? != cfg.directory {
        return Err(FAIL.into());
    }
    let dest = cfg.directory.join(format!(
        "opshub-{}-{}-{}.opsbak",
        root(id),
        now(),
        Uuid::new_v4()
    ));
    let r = Request {
        drill:false,
        action: "backup".into(),
        id: id.into(),
        passphrase: cfg.passphrase,
        job: Uuid::new_v4().to_string(),
        mode: "both".into(),
        password: String::new(),
        tables: vec![],
        token: String::new(),
        remote: false,
    };
    let check = Scheduled {
        dest,
        project: project.to_owned(),
        profile: cfg.profile,
    };
    // 锁定后丢弃任务，JDBC 子进程由 kill_on_drop 回收，未发布的临时文件由 Output 清理。
    let job = tokio::time::timeout(
        Duration::from_secs(14400),
        run(s, jobs, &r, Channel::new(|_| Ok(())), Some(check)),
    );
    tokio::pin!(job);
    loop {
        tokio::select! {
          result=&mut job=>{result.map_err(|_|FAILED)??;break}
          _=tokio::time::sleep(Duration::from_secs(1))=>keys::guard(project)?,
        }
    }
    Ok(())
}

async fn tick(s: &Service, jobs: &Jobs) -> Result<()> {
    for (project, id) in s.db.due(now())? {
        if keys::guard(&project).is_err() {
            continue;
        }
        {
            let mut slot = jobs.active.lock().map_err(|_| ACTIVE)?;
            if slot.is_some() {
                return Ok(());
            }
            // 用户可能刚替换或停用计划，取得串行任务槽后复查。
            let status = s.db.status(&project, &id)?;
            if status["next"].as_i64().is_none_or(|n| n > now()) {
                continue;
            }
            *slot = Some((Uuid::new_v4().to_string(), None));
        }
        let outcome = perform(s, jobs, &project, &id).await;
        if outcome.is_err() {
            let _ = history::record(s, &project, &id, true, None);
        }
        let finished = now();
        let update=s.db.open().and_then(|db|db.execute("UPDATE dh_backup_schedule SET next_run=?1+3600*interval_hours,last_run=?1,result=?2,updated_at=CURRENT_TIMESTAMP WHERE project_id=?3 AND connection_id=?4",params![finished,outcome.is_ok(),project,id]).map_err(|_|FAIL.into()));
        *jobs.active.lock().map_err(|_| ACTIVE)? = None;
        crate::audit(
            "database_scheduled_backup",
            Uuid::parse_str(root(&id)).map_err(|_| INVALID)?,
            outcome.is_ok(),
        );
        update?;
    }
    Ok(())
}
pub fn start(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if tick(&app.state::<Service>(), &app.state::<Jobs>())
                .await
                .is_err()
            {
                crate::audit("backup_schedule_check", Uuid::nil(), false);
            }
        }
    });
}

#[test]
fn due_filter_and_persistence() {
    let file = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let db = Repository(file.clone());
    db.init_schedule().unwrap();
    db.open().unwrap().execute_batch("INSERT INTO dh_backup_schedule(project_id,connection_id,interval_hours,next_run,deleted,user_deleted) VALUES('p','a',1,25,0,0),('p','b',1,1,1,0),('p','c',1,1,0,1);").unwrap();
    let c = db.open().unwrap();
    assert!(Repository::check_schedule(&c, "a").is_err());
    assert!(Repository::check_schedule(&c, "b").is_ok());
    assert!(db.due(24).unwrap().is_empty());
    assert_eq!(
        db.due(25).unwrap(),
        vec![("p".to_string(), "a".to_string())]
    );
    assert!(db.status("other", "a").unwrap().is_null());
    assert_eq!(db.status("p", "a").unwrap()["next"], 25);
    c.execute(
        "UPDATE dh_backup_schedule SET connection_id='db/sample/public' WHERE connection_id='a'",
        [],
    )
    .unwrap();
    assert!(Repository::check_schedule(&c, "db").is_err());
    assert!(Repository::check_schedule(&c, "db2").is_ok());
    drop(c);
    std::fs::remove_file(file).unwrap();
}

// 使用独立进程初始化全局项目密钥，并用本地假 JDBC 子进程走完整的任务调度和发布流程。
#[cfg(unix)]
#[tokio::test]
#[ignore = "仅单独运行，依赖 python3 和进程级项目密钥"]
async fn isolated_schedule_cycle() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let mut s = crate::tests::service();
    s.root = dir.clone();
    s.db = Repository(dir.join("workspace.sqlite"));
    s.db.init().unwrap();
    s.db.init_ops().unwrap();
    keys::init(&s.db).unwrap();
    let jobs = Jobs::default();
    let id = Uuid::new_v4().to_string();
    let p = Profile {
        kind: "mysql".into(),
        name: "fixture".into(),
        database: "sample".into(),
        env: "local".into(),
        host: "fixture.invalid".into(),
        port: 3306,
        ..Default::default()
    };
    let db = s.db.open().unwrap();
    db.execute(
        "INSERT INTO dh_connection(id,profile) VALUES(?1,?2)",
        params![id, json!(p).to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO dh_backup_schedule(project_id,connection_id,interval_hours,next_run) VALUES('',?1,1,0)",[&id]).unwrap();
    tick(&s, &jobs).await.unwrap();
    assert!(s.db.status("", &id).unwrap()["last"].is_null());
    keys::live().unwrap().seed_fixture("");
    let cfg = Config {
        passphrase: "fixture-only-backup".into(),
        directory: dir.clone(),
        profile: json!(p),
    };
    keys::put(&db, "", SERVICE, &id, &serde_json::to_vec(&cfg).unwrap()).unwrap();
    assert!(!fs::read(&s.db.0)
        .unwrap()
        .windows(cfg.passphrase.len())
        .any(|w| w == cfg.passphrase.as_bytes()));
    s.sessions
        .lock()
        .unwrap()
        .insert(id.clone(), "fixture-db".into());
    fs::create_dir_all(dir.join("runtime/bin")).unwrap();
    fs::create_dir_all(dir.join("drivers/mysql")).unwrap();
    fs::write(dir.join("drivers/mysql/test.jar"), []).unwrap();
    let child = dir.join("runtime/bin/java");
    fs::write(
        &child,
        r#"#!/usr/bin/env python3
import sys,json,pathlib
job=json.load(sys.stdin)
if job['action']=='test':
    assert job['password']=='fixture-db'
    print(json.dumps({'version':'fixture'}))
    sys.exit(0)
assert job['action']=='backup' and job['mode']=='both'
assert job['password']=='fixture-db' and job['passphrase']=='fixture-only-backup'
pathlib.Path(job['path']).write_bytes(b'fixture')
print(json.dumps({'result':{'rows':1}}))
"#,
    )
    .unwrap();
    fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
    crate::ops::health::probe(&s, "", "local", &id, "database")
        .await
        .unwrap();
    assert!(crate::ops::health::probe(&s, "", "dev", &id, "database")
        .await
        .is_err());
    *jobs.active.lock().unwrap() = Some(("manual".into(), None));
    tick(&s, &jobs).await.unwrap();
    assert!(s.db.status("", &id).unwrap()["last"].is_null());
    *jobs.active.lock().unwrap() = None;
    tick(&s, &jobs).await.unwrap();
    assert_eq!(s.db.status("", &id).unwrap()["success"], true);
    tick(&s, &jobs).await.unwrap();
    let files = || {
        fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "opsbak"))
            .count()
    };
    assert_eq!(files(), 1);
    assert!(s.db.remove(&id).is_err());
    db.execute(
        "UPDATE dh_connection SET profile=json_set(profile,'$.env','dev')",
        [],
    )
    .unwrap();
    db.execute("UPDATE dh_backup_schedule SET next_run=0", [])
        .unwrap();
    tick(&s, &jobs).await.unwrap();
    assert_eq!(s.db.status("", &id).unwrap()["success"], false);
    assert_eq!(files(), 1);
}
