use crate::{adapters, privacy::safe_text, project_keys, scope::root, service::Service};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "操作参数或目标无效";
fn field<'a>(o: &'a Value, k: &str) -> Result<&'a str> {
    o[k].as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 128
                && safe_text(v)
                && v.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        })
        .ok_or_else(|| INVALID.into())
}
#[tauri::command]
pub async fn database_admin(
    service: tauri::State<'_, Service>,
    id: String,
    action: String,
    options: Value,
) -> Result<Value> {
    let target = uuid::Uuid::parse_str(root(&id)).map_err(|_| INVALID)?;
    let db = &service.db;
    let p = db.scoped(&id)?.0;
    let project = db.owner(root(&id))?;
    project_keys::guard(&project)?;
    if options.to_string().len() > if action == "view_save" { 131072 } else { 4096 } {
        return Err(INVALID.into());
    }
    let redis_plan = action == "redis_plan" && p.kind == "redis";
    let redis_action = if redis_plan {
        options["operation"].as_str().ok_or(INVALID)?
    } else {
        action.as_str()
    };
    let mut data = json!({});
    let description = match (p.kind.as_str(), action.as_str()) {
        ("mysql" | "postgres", "admin_info" | "view_save" | "account_change") => {
            let name = field(&options, "name")?;
            let op = options["op"].as_str().ok_or(INVALID)?;
            if !matches!(
                (action.as_str(), op),
                ("admin_info", "replace")
                    | ("view_save", "create" | "replace")
                    | (
                        "account_change",
                        "create" | "password" | "role" | "grant" | "revoke" | "join" | "leave"
                    )
            ) {
                return Err(INVALID.into());
            }
            let host = options["host"].as_str().unwrap_or("");
            if host.len() > 128
                || !host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-%:".contains(c))
            {
                return Err(INVALID.into());
            }
            let role = if matches!(op, "join" | "leave") {
                field(&options, "role")?
            } else {
                ""
            };
            data = json!({"options":options});
            format!("{op} · {} {name} {host} {role} · 修改立即生效", p.schema)
        }
        ("mysql" | "postgres", "table_grant" | "table_revoke") => {
            let account = field(&options, "account")?;
            let host = options["host"].as_str().ok_or(INVALID)?;
            let schema = field(&options, "schema")?;
            let table = field(&options, "table")?;
            let permission = field(&options, "permission")?;
            if !matches!(permission, "SELECT" | "UPDATE" | "INSERT" | "DELETE")
                || (p.kind == "mysql" && (schema != p.database || host.is_empty()))
                || (p.kind == "postgres" && !host.is_empty())
                || host.len() > 255
                || !host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-%:".contains(c))
            {
                return Err(INVALID.into());
            }
            let grant = action == "table_grant";
            data = json!({"account":account,"host":host,"schema":schema,"table":table,"permission":permission,"grant":grant});
            let op = if grant { "授予" } else { "撤销" };
            format!("{op} {account} {host} · {schema}.{table} · {permission}（直接权限，立即生效）")
        }
        ("mysql" | "postgres", "end_blocker" | "cancel_blocker") => {
            let pid = options["pid"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|i| *i > 0)
                .ok_or(INVALID)?;
            let stop = action == "end_blocker";
            data = json!({"pid":pid,"terminate":stop,"transaction":options["transaction"],"statement":options["statement"]});
            format!(
                "{} · 阻塞会话 {pid}",
                if stop {
                    "断开会话，未提交事务可能回滚"
                } else {
                    "取消当前查询"
                }
            )
        }
        ("redis", _) => crate::redis_keys::describe(&p, redis_action, &options)?,
        ("mongo", "create_index" | "drop_index") => {
            let col = field(&options, "name")?;
            let index = field(&options, "index")?;
            if index == "_id_" {
                return Err(INVALID.into());
            }
            if action == "create_index" {
                let spec = index_spec(&options)?;
                format!(
                    "集合 {col} 新建索引 {index} · {} {}",
                    spec,
                    if spec.contains_key("expireAfterSeconds") {
                        "TTL 会自动永久删除过期文档，无法撤销"
                    } else {
                        ""
                    }
                )
            } else {
                format!("集合 {col} 删除普通索引 {index} · 可能影响性能")
            }
        }
        _ => return Err(INVALID.into()),
    };
    if !redis_plan && action != "admin_info" {
        p.writable()?;
        crate::backup::confirm(format!(
            "{} · {} · {} / {}\n{}",
            p.env, p.name, p.host, p.database, description
        ))
        .await?;
    }
    let password = {
        let _g = service.credentials.lock().map_err(|_| INVALID)?;
        let (latest, saved) = db.scoped(&id)?;
        if json!(latest) != json!(p) || db.owner(root(&id))? != project {
            return Err("连接已变化".into());
        }
        project_keys::guard(&project)?;
        service.session_secret(&id, saved)?
    };
    let operation = async {
        if p.kind == "redis" {
            let (mut conn, _lease) = adapters::redis_connection(&service, &p, &password).await?;
            return crate::redis_keys::run(&mut conn, redis_action, &options, redis_plan).await;
        }
        if p.kind != "mongo" {
            return adapters::jdbc_payload(
                &service,
                &p,
                &password,
                if matches!(
                    action.as_str(),
                    "admin_info" | "view_save" | "account_change"
                ) {
                    &action
                } else if action.starts_with("table_") {
                    "change_grant"
                } else {
                    "blocker"
                },
                data,
            )
            .await;
        }
        let (address, _lease) = service.route(&p).await?;
        let mongo = adapters::mongo_database(&address, &password).await?;
        change_index(&mongo, &action, &options).await
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(25), operation)
        .await
        .unwrap_or_else(|_| Err("操作超时，结果待核实，请刷新".into()));
    if !redis_plan && action != "admin_info" {
        crate::audit(&action, target, result.is_ok());
    }
    result
}
fn index_spec(o: &Value) -> Result<Document> {
    let mut keys = Document::new();
    let extra = match o.get("extra") {
        Some(v) => v.as_array().ok_or(INVALID)?.as_slice(),
        None => &[],
    };
    if extra.len() > 15 {
        return Err(INVALID.into());
    }
    for part in std::iter::once(o).chain(extra) {
        let k = field(part, "field")?;
        let d = part["direction"]
            .as_i64()
            .filter(|v| matches!(v, -1 | 1))
            .ok_or(INVALID)?;
        if k.split('.').any(str::is_empty) || keys.contains_key(k) {
            return Err(INVALID.into());
        }
        keys.insert(k, d as i32);
    }
    let mut spec = doc! {"name":field(o,"index")?};
    if o["unique"] == true {
        spec.insert("unique", true);
    }
    if !o["ttl"].is_null() {
        if keys.len() != 1
            || keys.contains_key("_id")
            || o["unique"] == true
            || o["disposable"] != true
        {
            return Err("TTL 仅限已确认可过期的非核心集合及单个日期字段".into());
        }
        let ttl = o["ttl"]
            .as_u64()
            .filter(|v| *v <= i32::MAX as u64)
            .ok_or(INVALID)?;
        spec.insert("expireAfterSeconds", ttl as i32);
    }
    spec.insert("key", keys);
    Ok(spec)
}
pub(crate) async fn change_index(
    mongo: &mongodb::Database,
    action: &str,
    options: &Value,
) -> Result<Value> {
    let col = crate::mongo_edit::collection(mongo, field(options, "name")?).await?;
    let name = field(options, "index")?;
    let fail = "索引操作未确认，请刷新核对权限与现有定义";
    if action == "create_index" {
        let spec = index_spec(options)?;
        mongo
            .run_command(doc! {"createIndexes":col.name(),"indexes":[spec],"maxTimeMS":18000})
            .await
            .map_err(|_| fail)?;
    } else if action == "drop_index" {
        let mut list = col.list_indexes().await.map_err(|_| fail)?;
        let mut valid = false;
        while let Some(idx) = list.try_next().await.map_err(|_| fail)? {
            if adapters::inspect::plain_index(&idx)
                && idx.options.as_ref().and_then(|o| o.name.as_deref()) == Some(name)
                && idx.keys.to_string() == options["keys"].as_str().unwrap_or("")
            {
                valid = true;
                break;
            }
        }
        if !valid {
            return Err("定义已变化或不是普通索引".into());
        }
        col.drop_index(name).await.map_err(|_| fail)?;
    } else {
        return Err(INVALID.into());
    }
    Ok(json!({"sent":true}))
}
