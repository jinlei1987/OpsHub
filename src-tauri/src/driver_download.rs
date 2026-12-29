//! 驱动只从固定坐标和下载源获取。版本号经校验后由后端拼出地址，前端不传入 URL 或路径。
use crate::{drivers::validate_kind, service::Service};
use ring::digest;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tauri::{ipc::Channel, State};
use tokio::sync::oneshot;
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;
#[derive(Debug)]
struct Artifact {
    kind: &'static str,
    path: &'static str,
    name: &'static str,
    recommended: &'static str,
    sha256: &'static str,
}
// 推荐版本的摘要在中央仓库与镜像各下载一次逐字节比对，并与仓库发布的校验值核对后写入。
const ARTIFACTS: [Artifact; 3] = [
    Artifact {
        kind: "mysql",
        path: "com/mysql/mysql-connector-j",
        name: "mysql-connector-j",
        recommended: "9.1.0",
        sha256: "8776e2ebc46072c9a47ea59d98298c4273bd9f16a7b26b5dfa4744535aa26c62",
    },
    Artifact {
        kind: "dm",
        path: "com/dameng/DmJdbcDriver18",
        name: "DmJdbcDriver18",
        recommended: "8.1.3.140",
        sha256: "9af4ff4d6ed15948507f528a18ab9b7196b3600d9169ad7998c19869031a3c6f",
    },
    Artifact {
        kind: "kingbase",
        path: "cn/com/kingbase/kingbase8",
        name: "kingbase8",
        recommended: "9.0.1",
        sha256: "662ad6f0646cc3fb9b552c9fff93e09bf9eb12e4a9f33f0dec18a624cb48104c",
    },
];
const SOURCES: [(&str, &str); 2] = [
    ("central", "https://repo.maven.apache.org/maven2/"),
    ("aliyun", "https://maven.aliyun.com/repository/public/"),
];
const META: usize = 1024 * 1024;

fn artifact(kind: &str) -> Result<&'static Artifact> {
    validate_kind(kind)?;
    ARTIFACTS
        .iter()
        .find(|a| a.kind == kind)
        .ok_or_else(|| "此数据库的驱动需从厂商获取后导入".into())
}
pub(crate) fn downloadable(kind: &str) -> bool {
    ARTIFACTS.iter().any(|a| a.kind == kind)
}
fn base(source: &str) -> Result<&'static str> {
    SOURCES
        .iter()
        .find(|(name, _)| *name == source)
        .map(|(_, url)| *url)
        .ok_or_else(|| "未知的驱动下载源".into())
}
fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && !version.contains("..")
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}
fn rank(version: &str) -> Vec<u64> {
    // 按数字段比较，9.10.0 排在 9.9.0 之后。
    let mut parts = vec![];
    let mut digits = String::new();
    for b in version.bytes().chain(Some(b'a')) {
        if b.is_ascii_digit() {
            digits.push(b as char);
        } else if !digits.is_empty() {
            parts.push(digits.parse::<u64>().unwrap_or(u64::MAX));
            digits.clear();
        }
    }
    parts
}
fn versions(xml: &str, recommended: &str) -> Vec<(String, bool)> {
    let mut found: Vec<String> = vec![];
    let mut rest = xml;
    while let Some((_, tail)) = rest.split_once("<version>") {
        let Some((text, tail)) = tail.split_once("</version>") else {
            break;
        };
        rest = tail;
        let text = text.trim();
        if valid_version(text) && !found.iter().any(|v| v == text) {
            found.push(text.to_owned());
        }
    }
    found.sort_by(|a, b| rank(b).cmp(&rank(a)).then_with(|| b.cmp(a)));
    found.sort_by_key(|v| v != recommended);
    found
        .into_iter()
        .map(|v| {
            let recommended = v == recommended;
            (v, recommended)
        })
        .collect()
}
fn url(base: &str, a: &Artifact, version: &str) -> String {
    format!("{base}{}/{version}/{}-{version}.jar", a.path, a.name)
}
fn coordinate(a: &Artifact) -> String {
    let group = a.path.rsplit_once('/').map_or(a.path, |(g, _)| g);
    format!("{}:{}", group.replace('/', "."), a.name)
}
fn hex(digest: digest::Digest) -> String {
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
fn allowed_redirect(origin: &url::Url, next: &url::Url, hops: usize) -> bool {
    hops <= 3
        && next.origin() == origin.origin()
        && next.scheme() == "https"
        && next.username().is_empty()
        && next.password().is_none()
}
fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .use_rustls_tls()
        // 仓库与镜像偶有跳转，仅允许少量同源跳转。
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let history = attempt.previous();
            if history
                .first()
                .is_some_and(|first| allowed_redirect(first, attempt.url(), history.len()))
            {
                attempt.follow()
            } else {
                attempt.error("下载源跳转被拒绝")
            }
        }))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "无法初始化驱动下载客户端".into())
}
async fn send(client: &reqwest::Client, url: &str, missing: &str) -> Result<reqwest::Response> {
    let mut attempts = 0;
    loop {
        attempts += 1;
        match client.get(url).send().await {
            Ok(response) => {
                return match response.error_for_status() {
                    Ok(response) => Ok(response),
                    Err(e) if e.status().is_some_and(|s| s.as_u16() == 404) => Err(missing.into()),
                    Err(_) => Err("驱动仓库响应异常，请稍后重试或切换下载源".into()),
                };
            }
            // 经代理访问中央仓库时 TLS 握手偶发失败，连接阶段自动重试一次。
            Err(_) if attempts < 2 => tokio::time::sleep(Duration::from_millis(400)).await,
            Err(_) => return Err("无法连接驱动仓库，请检查网络或切换下载源".into()),
        }
    }
}
async fn body(mut response: reqwest::Response, cap: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(part) = response.chunk().await.map_err(|_| "响应中断")? {
        if data.len() + part.len() > cap {
            return Err("仓库响应超出预期大小".into());
        }
        data.extend_from_slice(&part);
    }
    Ok(data)
}
async fn checksum(client: &reqwest::Client, url: &str) -> Result<(&'static str, String)> {
    // 中央仓库对新工件提供 sha256，老工件只有 sha1。
    for (algo, len) in [("sha256", 64), ("sha1", 40)] {
        if let Ok(response) = send(client, &format!("{url}.{algo}"), "").await {
            if let Ok(data) = body(response, 4096).await {
                let value = String::from_utf8_lossy(&data)
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Ok((algo, value));
                }
            }
        }
    }
    Err("仓库未提供校验值，已放弃加载".into())
}

pub(crate) async fn fetch(
    svc: &Service,
    kind: &str,
    version: &str,
    source: &str,
    cancel: &mut oneshot::Receiver<()>,
    progress: Option<&Channel<Value>>,
) -> Result<Value> {
    let a = artifact(kind)?;
    let base = base(source)?;
    if !valid_version(version) {
        return Err("驱动版本号无效".into());
    }
    let client = client()?;
    let url = url(base, a, version);
    let response = tokio::select! {
        r = send(&client, &url, "仓库中没有这个版本") => r?,
        _ = &mut *cancel => return Err("已取消下载".into()),
    };
    let total = response.content_length();
    let mut response = response;
    let mut sha256 = digest::Context::new(&digest::SHA256);
    let mut sha1 = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    let mut data = Vec::new();
    let mut last = Instant::now();
    loop {
        let chunk = tokio::select! {
            c = response.chunk() => c.map_err(|_| "驱动下载中断，请重试")?,
            _ = &mut *cancel => return Err("已取消下载".into()),
        };
        let Some(part) = chunk else {
            break;
        };
        if data.len() + part.len() > crate::drivers::LIMIT as usize {
            return Err("驱动文件超过 64 MiB，已停止下载".into());
        }
        sha256.update(&part);
        sha1.update(&part);
        data.extend_from_slice(&part);
        if last.elapsed() >= Duration::from_millis(200) {
            last = Instant::now();
            if let Some(progress) = progress {
                let _ = progress.send(json!({"downloaded": data.len(), "total": total}));
            }
        }
    }
    if let Some(progress) = progress {
        let _ = progress.send(json!({"downloaded": data.len(), "total": data.len() as u64}));
    }
    if data.is_empty() {
        return Err("仓库返回了空文件，请切换下载源".into());
    }
    // 推荐版本只认内置摘要，其余版本按仓库发布的校验值核对，取不到时不加载。
    let (algo, expected, note) = if version == a.recommended {
        ("sha256", a.sha256.to_owned(), "与内置校验值一致")
    } else {
        tokio::select! {
            r = checksum(&client, &url) => {
                let (algo, value) = r?;
                (algo, value, "与仓库发布校验值一致")
            }
            _ = &mut *cancel => return Err("已取消下载".into()),
        }
    };
    let actual = if algo == "sha1" {
        hex(sha1.finish())
    } else {
        hex(sha256.finish())
    };
    if actual != expected {
        return Err("下载内容与校验值不一致，已放弃加载".into());
    }
    // 落到临时目录后交给与本地文件相同的检查与信任流程。
    crate::drivers::clean_staging();
    let file = crate::drivers::stage(&data)?;
    let staged = file.clone();
    let mut result = match svc.inspect_driver(a.kind, file).await {
        Ok(result) => result,
        Err(err) => {
            crate::drivers::discard(&staged);
            return Err(err);
        }
    };
    let host = base.trim_start_matches("https://").trim_end_matches('/');
    result["file"] = json!(format!("{}-{version}.jar", a.name));
    result["info"]["source"] = json!(format!("{host} · {}:{version} · {note}", coordinate(a)));
    Ok(result)
}

#[tauri::command]
pub async fn driver_versions(kind: String, source: String) -> Result<Value> {
    let a = artifact(&kind)?;
    let url = format!("{}{}/maven-metadata.xml", base(&source)?, a.path);
    let client = client()?;
    tokio::time::timeout(Duration::from_secs(15), async {
        let data = body(
            send(&client, &url, "仓库中没有此驱动的信息").await?,
            META,
        )
        .await?;
        Ok::<_, String>(json!({
            "coordinate": coordinate(a),
            "versions": versions(&String::from_utf8_lossy(&data), a.recommended)
                .into_iter()
                .map(|(version, recommended)| json!({"version": version, "recommended": recommended}))
                .collect::<Vec<_>>(),
        }))
    })
    .await
    .map_err(|_| "获取驱动版本列表超时，请检查网络或切换下载源".to_string())?
}
#[tauri::command]
pub async fn driver_download(
    kind: String,
    version: String,
    source: String,
    request: String,
    progress: Channel<Value>,
    service: State<'_, Service>,
) -> Result<Value> {
    let request = Uuid::parse_str(&request).map_err(|_| "下载请求无效")?;
    let (tx, mut rx) = oneshot::channel();
    {
        let mut tasks = service.drivers.downloads.lock().unwrap();
        if tasks.len() >= 4 {
            return Err("已有下载进行中，请稍后再试".into());
        }
        tasks.insert(request, tx);
    }
    let result = tokio::time::timeout(
        Duration::from_secs(180),
        fetch(
            service.inner(),
            &kind,
            &version,
            &source,
            &mut rx,
            Some(&progress),
        ),
    )
    .await
    .unwrap_or_else(|_| Err("驱动下载超时，请检查网络或切换下载源".into()));
    service.drivers.downloads.lock().unwrap().remove(&request);
    crate::audit("driver_download", request, result.is_ok());
    result
}
#[tauri::command]
pub fn driver_download_cancel(request: String, service: State<Service>) {
    if let Ok(id) = Uuid::parse_str(&request) {
        if let Some(tx) = service.drivers.downloads.lock().unwrap().remove(&id) {
            let _ = tx.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_on_the_selected_https_origin() {
        let u = |v: &str| url::Url::parse(v).unwrap();
        let start = u("https://a.invalid/a");
        assert!(allowed_redirect(&start, &u("https://a.invalid/b"), 3));
        assert!(!allowed_redirect(&start, &start, 4));
        for other in [
            "https://b.invalid/",
            "http://a.invalid/",
            "https://a.invalid:8443/",
        ] {
            assert!(!allowed_redirect(&start, &u(other), 1));
        }
    }
    #[test]
    fn metadata_lists_recommended_first_and_drops_invalid_versions() {
        let xml = r#"<metadata><versioning><versions>
            <version>8.0.33</version><version>9.9.0</version><version>9.10.0</version>
            <version>9.1.0</version><version>9.1.0</version><version>../etc</version>
            <version>9.0.0&amp;lt;x</version><version></version>
        </versions></versioning></metadata>"#;
        let list = versions(xml, "9.1.0");
        let names: Vec<&str> = list.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(names, ["9.1.0", "9.10.0", "9.9.0", "8.0.33"]);
        assert!(list[0].1);
        assert!(list[1..].iter().all(|(_, recommended)| !recommended));
        assert_eq!(versions("", "9.1.0"), vec![]);
    }
    #[test]
    fn only_catalog_kinds_sources_and_versions_are_accepted() {
        assert!(artifact("redis").is_err());
        assert!(artifact("gbase8a").unwrap_err().contains("厂商"));
        assert_eq!(artifact("mysql").unwrap().recommended, "9.1.0");
        assert!(downloadable("dm") && downloadable("kingbase"));
        assert!(!downloadable("postgres") && !downloadable("gbase8s"));
        assert!(base("central")
            .unwrap()
            .starts_with("https://repo.maven.apache.org/"));
        assert!(base("aliyun")
            .unwrap()
            .starts_with("https://maven.aliyun.com/"));
        assert!(base("https://evil.example/").is_err());
        for bad in ["", "../x", "9.1.0/../../x", "1.0 alpha", "1.0?x=1"] {
            assert!(!valid_version(bad), "{bad}");
        }
        for good in ["9.1.0", "8.0.33", "9.0.1.jre7", "1.0.0-beta_1+build"] {
            assert!(valid_version(good), "{good}");
        }
        assert_eq!(
            url(base("central").unwrap(), artifact("mysql").unwrap(), "9.1.0"),
            "https://repo.maven.apache.org/maven2/com/mysql/mysql-connector-j/9.1.0/mysql-connector-j-9.1.0.jar"
        );
        assert_eq!(
            coordinate(artifact("kingbase").unwrap()),
            "cn.com.kingbase:kingbase8"
        );
    }
}
