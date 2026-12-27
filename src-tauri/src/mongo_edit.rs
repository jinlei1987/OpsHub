use crate::{adapters::mongo_database, privacy::safe_text, service::Service, vault::Snapshot};
use mongodb::{
    bson::{self, doc, Bson, Document},
    options::Collation,
    Collection,
};
use serde::Deserialize;
use serde_json::json;

type Result<T> = std::result::Result<T, String>;
const CONFLICT: &str = "原文档已变化、同名标识冲突或权限不足，请刷新核对";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    operation: String,
    collection: String,
    identity: String,
    before: String,
    after: String,
}
fn valid(v: &Bson) -> bool {
    match v {
        Bson::Document(d) => d
            .iter()
            .all(|(k, v)| !k.starts_with('$') && !k.contains(['.', '\0']) && valid(v)),
        Bson::Array(rows) => rows.iter().all(valid),
        Bson::Double(n) => n.is_finite(),
        Bson::String(_)
        | Bson::Boolean(_)
        | Bson::Int32(_)
        | Bson::Int64(_)
        | Bson::Null
        | Bson::ObjectId(_)
        | Bson::DateTime(_) => true,
        _ => false,
    }
}
pub(crate) fn identity(id: &Bson) -> Option<String> {
    if !matches!(
        id,
        Bson::ObjectId(_) | Bson::String(_) | Bson::Int32(_) | Bson::Int64(_)
    ) {
        return None;
    }
    let raw = id.clone().into_canonical_extjson().to_string();
    (raw.len() <= 512 && safe_text(&raw)).then_some(raw)
}
fn decode(raw: &str) -> Result<Bson> {
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|_| "请检查 JSON")?;
    Bson::try_from(v).map_err(|_| "请检查扩展 JSON 类型".into())
}
fn simple() -> Collation {
    Collation::builder().locale("simple".to_string()).build()
}
pub(crate) async fn collection(db: &mongodb::Database, name: &str) -> Result<Collection<Document>> {
    if name.is_empty()
        || name.len() > 255
        || name.contains(['\0', '$', '\n', '\r'])
        || name.starts_with("system.")
        || !safe_text(name)
    {
        return Err("集合名称无效".into());
    }
    let names = db
        .list_collection_names()
        .filter(doc! {"name":name,"type":"collection"})
        .await
        .map_err(|_| "无法验证集合及权限")?;
    if names != [name] {
        return Err("只支持已存在的普通集合".into());
    }
    Ok(db.collection::<Document>(name))
}
// 以原始 BSON 整体作为比较条件，避免用前端传入的查询条件更新多行。
async fn apply(
    col: &Collection<Document>,
    from: Option<&Document>,
    to: Option<&Document>,
) -> Result<()> {
    let Some(old) = from else {
        col.insert_one(to.ok_or("缺少新文档")?)
            .await
            .map_err(|_| CONFLICT)?;
        return Ok(());
    };
    let filter = doc! {"_id":old.get("_id").ok_or(CONFLICT)?.clone(),"$expr":{"$eq":["$$ROOT",{"$literal":old.clone()}]}};
    let count = if let Some(next) = to {
        col.replace_one(filter, next)
            .collation(simple())
            .await
            .map_err(|_| CONFLICT)?
            .modified_count
    } else {
        col.delete_one(filter)
            .collation(simple())
            .await
            .map_err(|_| CONFLICT)?
            .deleted_count
    };
    if count != 1 {
        return Err(CONFLICT.into());
    }
    Ok(())
}
impl Service {
    pub(crate) async fn change_doc(&self, id: &str, c: Change, password: &str) -> Result<()> {
        let _lock = self.bin.lock.try_lock().map_err(|_| "有操作进行中")?;
        self.db.get(id)?.0.writable()?;
        let (p, saved) = self.db.get(id)?;
        if p.kind != "mongo"
            || p.username.is_empty()
            || password.is_empty()
            || self.session_secret(id, saved)? != password
        {
            return Err("请核对 MongoDB 连接和密码".into());
        }
        if !matches!(c.operation.as_str(), "insert" | "replace" | "delete")
            || [&c.before, &c.after, &c.identity]
                .iter()
                .any(|s| s.len() > 131072 || !safe_text(s))
        {
            return Err("不支持敏感、超长或无效的文档变更".into());
        }
        let (target, _lease) = self.route(&p).await?;
        let db = mongo_database(&target, password).await?;
        let col = collection(&db, &c.collection).await?;
        let (key, old) = if c.operation == "insert" {
            (Bson::ObjectId(bson::oid::ObjectId::new()), None)
        } else {
            let key = decode(&c.identity)?;
            if identity(&key).as_ref() != Some(&c.identity) {
                return Err("不支持该标识类型".into());
            }
            let original = col
                .find_one(doc! {"_id":key.clone()})
                .collation(simple())
                .await
                .map_err(|_| CONFLICT)?
                .ok_or(CONFLICT)?;
            let mut body = original.clone();
            if body.remove("_id") != Some(key.clone())
                || serde_json::to_string(&Bson::Document(body).into_canonical_extjson())
                    .map_err(|_| CONFLICT)?
                    != c.before
            {
                return Err(CONFLICT.into());
            }
            (key, Some(original))
        };
        let next = if c.operation == "delete" {
            None
        } else {
            let value = decode(&c.after)?;
            let body = value.as_document().ok_or("需要 JSON 对象")?;
            if body.contains_key("_id")
                || !valid(&value)
                || !safe_text(&value.clone().into_canonical_extjson().to_string())
            {
                return Err("含有特殊字段、敏感数据或不支持的 BSON 类型".into());
            }
            let mut doc = doc! {"_id":key};
            doc.extend(body.clone());
            Some(doc)
        };
        let mut backup = Document::new();
        if let Some(d) = &old {
            backup.insert("old", d.clone());
        }
        if let Some(d) = &next {
            backup.insert("next", d.clone());
        }
        let snap = Snapshot {
            name: c.collection,
            value: bson::to_vec(&backup).map_err(|_| "无法备份文档")?,
            ttl: -1,
            edit: Some(json!({"kind":"mongoDocument","operation":c.operation})),
        };
        let item = self.stage_change(id, &snap)?;
        apply(&col, old.as_ref(), next.as_ref()).await?;
        self.db.mark_deleted(&item)
    }
    pub(crate) async fn restore_doc(&self, id: &str, item: &str, snap: Snapshot) -> Result<()> {
        let (p, saved) = self.db.get(id)?;
        if p.kind != "mongo" {
            return Err("连接已更改".into());
        }
        let (target, _lease) = self.route(&p).await?;
        let db = mongo_database(&target, &self.session_secret(id, saved)?).await?;
        let col = collection(&db, &snap.name).await?;
        let backup: Document = bson::from_slice(&snap.value).map_err(|_| "文档副本损坏")?;
        self.db.read_copy(item)?;
        apply(
            &col,
            backup.get_document("next").ok(),
            backup.get_document("old").ok(),
        )
        .await?;
        self.db.finish(item, true)
    }
}
#[tauri::command]
pub async fn mongo_update(
    service: tauri::State<'_, Service>,
    id: String,
    change: Change,
    password: String,
) -> Result<()> {
    let target = uuid::Uuid::parse_str(&id).map_err(|_| "连接无效")?;
    let result = crate::recycle::bounded(service.change_doc(&id, change, &password)).await;
    crate::audit("mongo_update", target, result.is_ok());
    result
}
