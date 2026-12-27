use super::*;
use crate::privacy::safe_text;
const REDIS: &str = "Redis 诊断失败，请核对版本与命令权限";
pub(super) async fn redis_info(
    c: &mut redis::aio::MultiplexedConnection,
    mode: &str,
) -> Result<Value> {
    match mode {
        "memory" | "commandstats" => {
            let raw: String = redis::cmd("INFO")
                .arg(mode)
                .query_async(c)
                .await
                .map_err(|_| REDIS)?;
            let mut rows = vec![];
            for line in raw.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    if k.starts_with("cmdstat_")
                        || matches!(
                            k,
                            "used_memory"
                                | "used_memory_peak"
                                | "used_memory_rss"
                                | "maxmemory"
                                | "mem_fragmentation_ratio"
                                | "used_memory_dataset"
                                | "used_memory_overhead"
                        )
                    {
                        rows.push(json!([k.trim_start_matches("cmdstat_"), v]));
                    }
                }
            }
            Ok(json!({"rows":rows}))
        }
        "slow" => {
            // 慢日志绝不把参数、地址和客户端名称发往界面。
            let items: Vec<Vec<redis::Value>> = redis::cmd("SLOWLOG")
                .arg("GET")
                .arg(50)
                .query_async(c)
                .await
                .map_err(|_| REDIS)?;
            let mut rows = vec![];
            for a in items {
                if let [redis::Value::Int(id), redis::Value::Int(time), redis::Value::Int(us), redis::Value::Array(args), ..] =
                    a.as_slice()
                {
                    let cmd = match args.first() {
                        Some(redis::Value::BulkString(s))
                            if s.len() <= 48
                                && s.iter()
                                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c)) =>
                        {
                            String::from_utf8_lossy(s).into_owned()
                        }
                        _ => "—".to_string(),
                    };
                    rows.push(json!([id, time, cmd, us]))
                }
            }
            Ok(json!({"rows":rows}))
        }
        "keys" => {
            let mut keys = std::collections::BTreeSet::new();
            let mut cursor = 0;
            for _ in 0..8 {
                let (next, batch): (u64, Vec<Vec<u8>>) = redis::cmd("SCAN")
                    .arg(cursor)
                    .arg("COUNT")
                    .arg(80)
                    .query_async(c)
                    .await
                    .map_err(|_| REDIS)?;
                cursor = next;
                keys.extend(batch.into_iter().filter(|k| k.len() <= 512).take(100));
                if cursor == 0 || keys.len() >= 500 {
                    break;
                }
            }
            let mut ttl = [0usize; 5];
            let mut rows = vec![];
            let keys: Vec<_> = keys.into_iter().take(500).collect();
            for batch in keys.chunks(50) {
                let mut pipe = redis::pipe();
                for k in batch {
                    pipe.cmd("MEMORY").arg("USAGE").arg(k).cmd("TTL").arg(k);
                }
                let values: Vec<Option<i64>> = pipe.query_async(c).await.map_err(|_| REDIS)?;
                for (k, v) in batch.iter().zip(values.as_chunks::<2>().0) {
                    if let [Some(size), Some(t)] = v {
                        if *t < -1 {
                            continue;
                        }
                        ttl[match *t {
                            -1 => 0,
                            0..=59 => 1,
                            60..=3599 => 2,
                            3600..=86399 => 3,
                            _ => 4,
                        }] += 1;
                        let key = std::str::from_utf8(k)
                            .ok()
                            .filter(|s| safe_text(s) && !s.chars().any(char::is_control))
                            .unwrap_or("已隐藏");
                        rows.push((size.to_owned(), json!([key, size, t])));
                    }
                }
            }
            rows.sort_by_key(|v| std::cmp::Reverse(v.0));
            Ok(
                json!({"ttl":ttl,"count":rows.len(),"rows":rows.into_iter().take(50).map(|v|v.1).collect::<Vec<_>>() }),
            )
        }
        _ => Err(REDIS.into()),
    }
}
// 列表与提交时使用同一个驱动元数据判断，前端不猜测可移除性。
pub(crate) fn plain_index(index: &mongodb::IndexModel) -> bool {
    let Some(o) = &index.options else {
        return false;
    };
    o.name
        .as_deref()
        .is_some_and(|n| !n.is_empty() && n != "_id_" && safe_text(n))
        && !o.unique.unwrap_or(false)
        && !o.sparse.unwrap_or(false)
        && !o.hidden.unwrap_or(false)
        && o.collation.is_none()
        && o.expire_after.is_none()
        && o.partial_filter_expression.is_none()
        && o.wildcard_projection.is_none()
        && !index.keys.is_empty()
        && index.keys.iter().all(|(key, v)| {
            !key.contains('$') && safe_text(key) && matches!(v.as_i32(), Some(-1 | 1))
        })
}
const MONGO: &str = "请核对集合、参数与 MongoDB 权限";
fn stages(s: &str) -> Result<Vec<Document>> {
    let mut pipeline: Vec<Document> =
        serde_json::from_str(s).map_err(|_| "管道必须为 JSON 数组")?;
    if pipeline.len() > 30
        || pipeline.iter().any(|d| {
            d.len() != 1
                || !matches!(
                    d.keys().next().map(String::as_str),
                    Some(
                        "$match"
                            | "$project"
                            | "$group"
                            | "$sort"
                            | "$skip"
                            | "$limit"
                            | "$unwind"
                            | "$count"
                            | "$addFields"
                            | "$set"
                            | "$unset"
                            | "$sample"
                            | "$sortByCount"
                            | "$replaceRoot"
                    )
                )
                || !safe_filter(&mongodb::bson::Bson::Document(d.clone()))
        })
    {
        return Err("仅支持白名单内的只读聚合阶段，禁止脚本".into());
    }
    pipeline.push(doc! {"$limit":101});
    Ok(pipeline)
}
pub(super) async fn mongo_info(db: &mongodb::Database, text: &str) -> Result<Value> {
    let opt: Value = serde_json::from_str(text).map_err(|_| MONGO)?;
    let name = opt["name"].as_str().ok_or(MONGO)?;
    let col = crate::mongo_edit::collection(db, name).await?;
    match opt["mode"].as_str() {
        Some("stats") => {
            let s = db
                .run_command(doc! {"collStats":name,"maxTimeMS":5000})
                .await
                .map_err(|_| MONGO)?;
            let rows: Vec<_> = [
                "count",
                "size",
                "storageSize",
                "avgObjSize",
                "nindexes",
                "totalIndexSize",
            ]
            .iter()
            .map(|k| json!([k, s.get(*k).map(|v| v.to_string())]))
            .collect();
            Ok(json!({"rows":rows}))
        }
        Some("indexes") => {
            let mut cur = col.list_indexes().await.map_err(|_| MONGO)?;
            let mut rows = vec![];
            while let Some(i) = cur.try_next().await.map_err(|_| MONGO)? {
                let allowed = plain_index(&i);
                let o = i.options.unwrap_or_default();
                rows.push(json!([
                    o.name,
                    i.keys.to_string(),
                    o.unique.unwrap_or(false),
                    allowed,
                    o.expire_after.map(|v| v.as_secs())
                ]))
            }
            Ok(json!({"rows":rows}))
        }
        Some("aggregate" | "explain") => {
            let pipeline = stages(opt["pipeline"].as_str().ok_or(MONGO)?)?;
            if opt["mode"] == "explain" {
                let out=db.run_command(doc!{"explain":{"aggregate":name,"pipeline":pipeline,"cursor":{},"allowDiskUse":false},"verbosity":"queryPlanner","maxTimeMS":8000}).await.map_err(|_|MONGO)?;
                let mut rows = vec![];
                plan(&serde_json::to_value(out).map_err(|_| MONGO)?, &mut rows);
                return Ok(json!({"rows":rows}));
            }
            let mut cur = col
                .aggregate(pipeline)
                .batch_size(10)
                .allow_disk_use(false)
                .max_time(std::time::Duration::from_secs(8))
                .await
                .map_err(|_| MONGO)?;
            let mut rows = vec![];
            let mut bytes = 0;
            while let Some(item) = cur.try_next().await.map_err(|_| MONGO)? {
                let s = serde_json::to_string(&item).map_err(|_| MONGO)?;
                bytes += s.len();
                if rows.len() == 100 || bytes > 512000 {
                    return Ok(json!({"rows":rows,"more":true}));
                }
                rows.push(json!([if safe_text(&s) {
                    s
                } else {
                    "已隐藏疑似敏感文档".to_string()
                }]));
            }
            Ok(json!({"rows":rows}))
        }
        _ => Err(MONGO.into()),
    }
}
fn plan(v: &Value, rows: &mut Vec<Value>) {
    match v {
        Value::Object(o) => {
            if let Some(s) = o.get("stage").and_then(Value::as_str) {
                rows.push(json!([s, o.get("indexName")]))
            }
            for (k, item) in o {
                if k.starts_with('$') && safe_text(k) {
                    rows.push(json!([k, "—"]))
                }
                if !matches!(
                    k.as_str(),
                    "command" | "parsedQuery" | "filter" | "rejectedPlans"
                ) {
                    plan(item, rows)
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                plan(x, rows)
            }
        }
        _ => (),
    }
}
#[test]
fn only_read_pipeline() {
    assert!(stages(r#"[{"$out":"copy"}]"#).is_err());
    assert!(stages(r#"[{"$match":{"$where":"x"}}]"#).is_err());
    assert_eq!(stages(r#"[{"$group":{"_id":"$name"}}]"#).unwrap().len(), 2);
}
