use crate::model::Profile;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{ClientOptions, Credential, Tls, TlsOptions},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{io::AsyncWriteExt, process::Command};
type Result<T> = std::result::Result<T, String>;

pub async fn jdbc(
    svc: &crate::service::Service,
    p: &Profile,
    password: &str,
    action: &str,
    text: &str,
) -> Result<Value> {
    jdbc_payload(svc, p, password, action, json!({"text":text})).await
}
pub async fn jdbc_payload(
    svc: &crate::service::Service,
    p: &Profile,
    password: &str,
    action: &str,
    mut payload: Value,
) -> Result<Value> {
    let _lease = svc.drivers.access.read().await;
    let driver = svc.resolve_driver(p)?;
    let (mut target, _tunnel) = svc.route(p).await?;
    target.port = target.resolved_port().await?;
    target.bastion = None;
    payload["profile"] = json!(target);
    payload["password"] = json!(password);
    payload["action"] = json!(action);
    if let Some(class) = driver.class {
        payload["driverClass"] = json!(class);
    }
    bridge(&svc.root, Some(&driver.file), payload).await
}

#[cfg(windows)]
fn java_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}
#[cfg(not(windows))]
fn java_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub(crate) fn java(dir: &Path, file: Option<&Path>, class: &str) -> Result<Command> {
    // ojdbc 的清单可引用同目录的可选包，禁止 JVM 隐式加载未校验的文件。
    if let Some(jar) = file {
        if jar
            .with_file_name("oraclepki.jar")
            .try_exists()
            .map_err(|_| "无法检查驱动目录")?
        {
            return Err("驱动目录包含未验证的 oraclepki.jar，已阻止加载".into());
        }
    }
    let dir = java_path(dir);
    let classpath =
        std::env::join_paths(std::iter::once(dir.join("lib").join("*")).chain(file.map(java_path)))
            .map_err(|_| "驱动路径不合法")?;
    let mut command =
        Command::new(
            dir.join("runtime/bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" }),
        );
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
        .args([
            "-Xmx192m",
            "-Djava.awt.headless=true",
            "-Dfile.encoding=UTF-8",
            "-cp",
        ])
        .arg(classpath)
        .arg(class)
        .env_remove("JAVA_TOOL_OPTIONS")
        .env_remove("_JAVA_OPTIONS")
        .env_remove("JDK_JAVA_OPTIONS")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // 备份和事务会话只读取标准输出，不能保留无人消费的错误管道。
        .stderr(Stdio::null());
    Ok(command)
}

async fn jdbc_diagnostic(
    mut stream: impl tokio::io::AsyncRead + Unpin,
) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    // 只保留有限的启动诊断，超出部分继续读完，防止驱动写满管道阻塞。
    let mut prefix = Vec::new();
    (&mut stream).take(8192).read_to_end(&mut prefix).await?;
    tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
    Ok(prefix)
}

pub async fn bridge(dir: &Path, file: Option<&Path>, payload: Value) -> Result<Value> {
    let mut proc = java(dir, file, "dev.datahub.jdbc.Bridge")?
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "未能启动内置 Java 服务")?;
    let mut input = proc.stdin.take().ok_or("JDBC 服务不可用")?;
    let errors = proc.stderr.take().ok_or("JDBC 服务不可用")?;
    // 驱动可能在读取请求之前就输出诊断。并行处理三个管道，写完立即关闭 stdin。
    let send = async move { input.write_all(payload.to_string().as_bytes()).await };
    let (sent, output, diagnostic) =
        tokio::join!(send, proc.wait_with_output(), jdbc_diagnostic(errors));
    let mut out = output.map_err(|_| "JDBC 服务异常退出")?;
    out.stderr = diagnostic.unwrap_or_default();
    if sent.is_err() && out.status.success() {
        return Err("无法发送 JDBC 请求".into());
    }
    parse_jdbc_output(out)
}

// 厂商诊断可能带有路径、SQL 或凭据。只返回固定分类，绝不拼接原文。
fn jdbc_startup_hint(stderr: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(stderr);
    [
        (
            "ClassNotFoundException: dev.datahub.jdbc.Bridge",
            "ClassNotFoundException: dev.datahub.jdbc.Bridge，请检查内置 JDBC 服务",
        ),
        (
            "Could not find or load main class",
            "Java 主类加载失败，请检查内置 JDBC 服务",
        ),
        (
            "ClassNotFoundException",
            "ClassNotFoundException，请检查驱动类和路径",
        ),
        (
            "NoClassDefFoundError",
            "NoClassDefFoundError，请检查驱动依赖",
        ),
        ("UnsupportedClassVersionError", "驱动与内置 Java 版本不兼容"),
        ("OutOfMemoryError", "Java 内存不足"),
    ]
    .into_iter()
    .find_map(|(key, hint)| text.contains(key).then_some(hint))
}

pub(crate) fn parse_jdbc_output(out: std::process::Output) -> Result<Value> {
    let value: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let mut message = format!("JDBC 响应无效（进程状态：{}）", out.status);
        if let Some(hint) = jdbc_startup_hint(&out.stderr) {
            message.push('，');
            message.push_str(hint);
        }
        message
    })?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.into());
    }
    Ok(value)
}

pub async fn redis_request(
    svc: &crate::service::Service,
    p: &Profile,
    password: &str,
    action: &str,
    text: &str,
) -> Result<Value> {
    let (mut conn, _lease) = redis_connection(svc, p, password).await?;
    let fail = "Redis 操作失败，请检查命令权限";
    if action == "test" {
        redis::cmd("PING")
            .query_async::<String>(&mut conn)
            .await
            .map_err(|_| fail)?;
        return Ok(json!({"version":"Redis"}));
    }
    if action == "redis_inspect" {
        return inspect::redis_info(&mut conn, text).await;
    }
    let (mut cursor, pattern) = if action == "redis_scan" {
        let pair: (String, String) =
            serde_json::from_str(text).map_err(|_| "无效的 Redis 分页参数")?;
        (
            pair.0.parse::<u64>().map_err(|_| "无效的 Redis 游标")?,
            pair.1,
        )
    } else {
        (0, text.to_owned())
    };
    let pattern = if pattern.is_empty() { "*" } else { &pattern };
    let mut keys = Vec::new();
    let mut skipped = 0;
    let mut bytes = 0;
    for _ in 0..8 {
        let (next, batch): (u64, Vec<Vec<u8>>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(60)
            .query_async(&mut conn)
            .await
            .map_err(|_| fail)?;
        cursor = next;
        // SCAN 的 COUNT 只是提示，必须消费整批；截断后继续会永久漏掉这一批末尾的键。
        for raw in batch {
            if raw.len() > 4096 || raw.is_empty() {
                skipped += 1;
                continue;
            }
            match String::from_utf8(raw) {
                Ok(key) if !key.chars().any(char::is_control) => {
                    bytes += key.len();
                    keys.push(key);
                }
                _ => skipped += 1,
            }
        }
        if cursor == 0 || keys.len() >= 450 || bytes >= 524288 {
            break;
        }
    }
    keys.sort();
    keys.dedup();
    let next = (cursor != 0).then(|| cursor.to_string());
    if action == "catalog" {
        // 只对已选中的独立实例读拓扑。ACL 不允许时保留当前 DB，不推测数据库数量。
        let info = redis::cmd("INFO")
            .arg("keyspace")
            .query_async::<String>(&mut conn)
            .await
            .ok();
        let config = redis::cmd("CONFIG")
            .arg("GET")
            .arg("databases")
            .query_async::<Vec<String>>(&mut conn)
            .await
            .unwrap_or_default();
        let mut counts = std::collections::BTreeMap::new();
        if let Some(raw) = &info {
            for line in raw.lines() {
                if let Some((i, s)) = line.strip_prefix("db").and_then(|s| s.split_once(":keys=")) {
                    if let (Ok(n), Ok(count)) = (
                        i.parse::<u16>(),
                        s.split(',').next().unwrap_or("").parse::<u64>(),
                    ) {
                        counts.insert(n, count);
                    }
                }
            }
        }
        let max = config
            .get(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0)
            .min(1024);
        let mut ids = (0..max)
            .chain(counts.keys().copied())
            .collect::<std::collections::BTreeSet<_>>();
        ids.insert(p.database.parse().map_err(|_| fail)?);
        if info.is_some() {
            for i in &ids {
                counts.entry(*i).or_insert(0);
            }
        }
        let databases: Vec<_> = ids.iter().map(u16::to_string).collect();
        return Ok(
            json!({"version":"Redis","objects":keys,"redisCursor":next,"skipped":skipped,"databases":databases,"redisCounts":counts}),
        );
    }
    Ok(
        json!({"columns":["Key"],"rows":keys.into_iter().map(|k|vec![k]).collect::<Vec<_>>(),
        "more":next.is_some(),"redisCursor":next,"skipped":skipped}),
    )
}

pub(crate) async fn mongo_database(p: &Profile, password: &str) -> Result<mongodb::Database> {
    let mut options =
        ClientOptions::parse(format!("mongodb://{}:{}", p.host, p.resolved_port().await?))
            .await
            .map_err(|_| "MongoDB 地址无效")?;
    options.direct_connection = Some(true);
    options.server_selection_timeout = Some(std::time::Duration::from_secs(5));
    if p.tls {
        options.tls = Some(Tls::Enabled(TlsOptions::default()))
    }
    if !p.username.is_empty() {
        options.credential = Some(
            Credential::builder()
                .username(p.username.clone())
                .password(password.to_owned())
                .source(if p.server.is_empty() {
                    "admin".into()
                } else {
                    p.server.clone()
                })
                .build(),
        );
    }
    let client = mongodb::Client::with_options(options).map_err(|_| "MongoDB 参数无效")?;
    Ok(client.database(&p.database))
}
pub async fn mongo_request(p: &Profile, password: &str, action: &str, text: &str) -> Result<Value> {
    let db = mongo_database(p, password).await?;
    let fail = "MongoDB 请求失败，请检查地址、认证库和访问权限";
    if action == "test" {
        db.run_command(doc! {"ping":1}).await.map_err(|_| fail)?;
        return Ok(json!({"version":"MongoDB"}));
    }
    if action == "catalog" {
        let names = db.list_collection_names().await.map_err(|_| fail)?;
        return Ok(json!({"objects":names,"version":"MongoDB"}));
    }
    if action == "mongo_inspect" {
        return inspect::mongo_info(&db, text).await;
    }
    let opts: Value = if action == "mongo_page" {
        serde_json::from_str(text).map_err(|_| "查询参数错误")?
    } else {
        Value::Null
    };
    let text = opts["text"].as_str().unwrap_or(text);
    let (name, filter) = text.trim().split_once('\n').unwrap_or((text.trim(), "{}"));
    if name.is_empty() || name.contains('\0') {
        return Err("第一行请输入集合名，其余行填写 JSON 条件".into());
    }
    let filter: Document = serde_json::from_str(filter).map_err(|_| "筛选条件必须是 JSON 对象")?;
    if !safe_filter(&mongodb::bson::Bson::Document(filter.clone())) {
        return Err("禁止执行脚本和写入操作".into());
    }
    let collection = db.collection::<Document>(name);
    if action == "mongo_indexes" {
        let mut indexes = collection.list_indexes().await.map_err(|_| fail)?;
        let mut keys = vec![];
        while let Some(index) = indexes.try_next().await.map_err(|_| fail)? {
            keys.push(index.keys.to_string())
        }
        return Ok(json!({"indexes":keys}));
    }
    let skip = opts["skip"].as_u64().unwrap_or(0);
    let size = opts["size"].as_u64().unwrap_or(100);
    if !(1..=500).contains(&size) || skip > 10_000_000 {
        return Err("分页参数不合法".into());
    }
    let mut sort = Document::new();
    let mut projection = Document::new();
    for (key, doc) in [("sort", &mut sort), ("projection", &mut projection)] {
        if let Some(obj) = opts[key].as_object() {
            for (k, v) in obj {
                if k.is_empty() || k.contains(['$', '\0']) || k.len() > 256 {
                    return Err("字段名无效".into());
                }
                let n = v.as_i64().ok_or("排序和投影值必须为数字")?;
                if !(if key == "sort" {
                    n == 1 || n == -1
                } else {
                    n == 1 || n == 0
                }) {
                    return Err("投影仅允许 0/1，排序仅允许 1/-1".into());
                }
                doc.insert(k, n as i32);
            }
        }
    }
    if !sort.contains_key("_id") {
        sort.insert("_id", 1);
    }
    let mut identities = vec![];
    let full = projection.is_empty();
    let mut cursor = collection
        .find(filter)
        .sort(sort)
        .projection(projection)
        .skip(skip)
        .limit((size + 1) as i64)
        .batch_size(20)
        .await
        .map_err(|_| fail)?;
    let mut rows = vec![];
    let mut bytes = 0;
    let mut more = false;
    while let Some(mut row) = cursor.try_next().await.map_err(|_| fail)? {
        if rows.len() == size as usize {
            more = true;
            break;
        }
        identities.push(
            row.get("_id")
                .filter(|_| full)
                .and_then(crate::mongo_edit::identity),
        );
        let id = row.remove("_id").map(|i| i.to_string()).unwrap_or_default();
        let data =
            serde_json::to_string(&mongodb::bson::Bson::Document(row).into_canonical_extjson())
                .map_err(|_| "文档格式错误")?;
        bytes += data.len();
        if bytes > 2_000_000 {
            return Err("文档体积过大，请缩小范围".into());
        }
        rows.push(vec![id, data]);
    }
    Ok(
        json!({"mongoIds":identities,"columns":["_id","文档"],"rows":rows,"more":more,"stable":true}),
    )
}

pub async fn redis_connection(
    svc: &crate::service::Service,
    p: &Profile,
    password: &str,
) -> Result<(
    redis::aio::MultiplexedConnection,
    Option<crate::ops::tunnel::Lease>,
)> {
    let (p, lease) = svc.route(p).await?;
    let mut url = url::Url::parse(&format!(
        "{}://{}:{}/{}",
        if p.tls { "rediss" } else { "redis" },
        p.host,
        p.resolved_port().await?,
        p.database
    ))
    .map_err(|_| "Redis 地址无效")?;
    if !p.username.is_empty() {
        url.set_username(&p.username).map_err(|_| "用户名无效")?;
    }
    if !password.is_empty() {
        url.set_password(Some(password)).map_err(|_| "密码不可用")?;
    }
    let client = redis::Client::open(url.as_str()).map_err(|_| "Redis 参数无效")?;
    let conn = client
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| "Redis 连接失败，请检查地址、数据库和认证信息")?;
    Ok((conn, lease))
}

fn safe_filter(value: &mongodb::bson::Bson) -> bool {
    use mongodb::bson::Bson;
    match value {
        Bson::Document(doc) => doc.iter().all(|(k, v)| {
            !matches!(
                k.as_str(),
                "$where" | "$function" | "$accumulator" | "$out" | "$merge"
            ) && safe_filter(v)
        }),
        Bson::Array(values) => values.iter().all(safe_filter),
        Bson::JavaScriptCode(_) | Bson::JavaScriptCodeWithScope(_) => false,
        _ => true,
    }
}

pub(crate) mod inspect;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn jdbc_diagnostic_drains_large_stream_without_buffering_it_all() {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let send = async move {
            writer.write_all(&vec![b'x'; 1024 * 1024]).await.unwrap();
        };
        let (_, result) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(send, jdbc_diagnostic(reader))
        })
        .await
        .expect("诊断输出超过管道容量时仍应读至 EOF");
        assert_eq!(result.unwrap(), vec![b'x'; 8192]);
    }
}
