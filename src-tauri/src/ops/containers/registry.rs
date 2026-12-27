// 从桌面端访问用户明确指定的 HTTPS Registry V2 仓库。不跟随跳转，不沿用 Docker 登录态。
use super::{check_id, resources, Engine, Options, Result, Service, Target};
use crate::project_keys;
use base64::{engine::general_purpose::URL_SAFE, Engine as _};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{body::Bytes, client::conn::http1, Request};
use hyper_util::rt::TokioIo;
const STORE: &str = "docker-registry";
type Login = (String, String);
fn reference(t: &Target, o: &Options) -> String {
    super::rollout::fingerprint(json!([t.asset.id, t.asset.env, o.name]))
}
fn saved(t: &Target, o: &Options) -> Result<Option<Login>> {
    project_keys::guard(&t.asset.project)?;
    if !o.authenticated {
        return Ok(None);
    }
    let bytes = project_keys::get(&t.asset.project, STORE, &reference(t, o))
        .map_err(|_| "请先验证并保存当前仓库凭据")?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "仓库凭据不可用".into())
}
pub(super) async fn access(
    service: &Service,
    t: &Target,
    action: &str,
    o: &Options,
) -> Result<Value> {
    endpoint(o)?;
    let project = &t.asset.project;
    project_keys::guard(project)?;
    if action == "registryTags" {
        return tags(o, saved(t, o)?).await;
    }
    let remove = action == "registryLogout";
    let verb = if remove {
        "移除本机仓库凭据"
    } else {
        "验证并保存仓库凭据"
    };
    if !t.confirm(verb, &o.name).await {
        return Ok(json!({"cancelled":true}));
    }
    t.check(service)?;
    let key = reference(t, o);
    if remove {
        project_keys::remove(&service.db.open()?, project, STORE, &key)?;
        return Ok(json!({"ok":true}));
    }
    if o.account.is_empty()
        || o.account.contains(':')
        || o.account.len() > 256
        || o.credential.is_empty()
        || o.credential.len() > 4096
        || o.account.contains(char::is_control)
        || o.credential.contains(char::is_control)
    {
        return Err("请输入有效的仓库账号和凭据".into());
    }
    let login = (o.account.clone(), o.credential.clone());
    // 只在明确要求 Basic 认证且凭据通过验证后保存，公开端点不冒充验证成功。
    if o.authenticated {
        return Err("请重新输入凭据".into());
    }
    let response = tags(o, Some(login.clone())).await?;
    t.check(service)?;
    project_keys::put(
        &service.db.open()?,
        project,
        STORE,
        &key,
        &serde_json::to_vec(&login).map_err(|_| "无法保存凭据")?,
    )?;
    Ok(response)
}
use serde_json::{json, Value};
use std::time::Duration;

fn endpoint(o: &Options) -> Result<url::Url> {
    let host = &o.name;
    let path = &o.image;
    if host.len() > 253
        || host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        || path.len() > 255
        || path.split('/').any(|part| {
            part.is_empty()
                || !part.as_bytes()[0].is_ascii_alphanumeric()
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
        })
    {
        return Err("请检查仓库主机及小写镜像路径".into());
    }
    let mut url = url::Url::parse(&format!("https://{host}/v2/{path}/tags/list"))
        .map_err(|_| "仓库地址无效")?;
    if url.host_str().is_none() || host.ends_with(':') || url.port() == Some(0) {
        return Err("仓库地址无效".into());
    }
    url.query_pairs_mut().append_pair("n", "100");
    if !o.since.is_empty() {
        url.query_pairs_mut()
            .append_pair("last", super::resources::name(&o.since)?);
    }
    Ok(url)
}
async fn tags(o: &Options, login: Option<Login>) -> Result<Value> {
    let url = endpoint(o)?;
    let error = "无法访问镜像仓库，请核对本机网络、HTTPS 证书和路径";
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| error)?;
    let mut response = client.get(url.clone()).send().await.map_err(|_| error)?;
    if let Some((user, secret)) = login {
        if response.status() == 401 {
            if !response
                .headers()
                .get("www-authenticate")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.to_ascii_lowercase().starts_with("basic "))
            {
                return Err("此仓库需要其他认证方式，当前仅支持 HTTPS Basic".into());
            }
            response = client
                .get(url)
                .basic_auth(user, Some(secret))
                .send()
                .await
                .map_err(|_| error)?;
        } else if response.status() == 200 && !o.authenticated {
            return Err("公开路径无法验证凭据".into());
        }
    }
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("此仓库要求登录或当前账号没有读取权限".into()),
        404 => return Err("未找到镜像仓库或不支持 Registry V2".into()),
        _ => return Err(error.into()),
    }
    let more = response.headers().contains_key("link");
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| error)? {
        if bytes.len() + chunk.len() > 524288 {
            return Err("标签响应过大".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| error)?;
    if data["name"] != o.image {
        return Err("返回的仓库名不符".into());
    }
    let tags: Vec<String> = serde_json::from_value(
        data.get("tags")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(json!([])),
    )
    .map_err(|_| error)?;
    for tag in &tags {
        super::resources::name(tag)?;
    }
    Ok(json!({"tags":tags,"more":more}))
}
#[test]
fn registry_path_rejects_credentials_and_control_characters() {
    let mut o = Options {
        name: "registry.example.invalid:5443".into(),
        image: "demo/app".into(),
        ..Default::default()
    };
    assert_eq!(
        endpoint(&o).unwrap().as_str(),
        "https://registry.example.invalid:5443/v2/demo/app/tags/list?n=100"
    );
    for invalid in [
        "demo@registry",
        "host:0",
        "https://host",
        "host/path",
        "host\n",
    ] {
        o.name = invalid.into();
        assert!(endpoint(&o).is_err())
    }
    o.name = "registry.invalid".into();
    for invalid in ["../admin", "a//b", "a?b", "a:tag", "a#b"] {
        o.image = invalid.into();
        assert!(endpoint(&o).is_err())
    }
}

fn destination(o: &Options) -> Result<String> {
    let url = endpoint(o)?;
    let host = url.host_str().ok_or("无效主机")?;
    if !o.name.contains(['.', ':'])
        || o.name != o.name.to_ascii_lowercase()
        || host.ends_with('.')
        || matches!(host, "index.docker.io" | "docker.io" | "localhost")
        || o.name.contains("..")
        || o.name != url[url::Position::BeforeHost..url::Position::AfterPort]
    {
        return Err("请使用完整、规范的私有仓库主机名".into());
    }
    resources::image(&o.path)?;
    check_id(
        o.revision
            .strip_prefix("sha256:")
            .ok_or("请选择源镜像版本")?,
    )?;
    let dest = format!("{}/{}:{}", o.name, o.image, resources::name(&o.tag)?);
    resources::image(&dest)?;
    Ok(dest)
}
pub(super) fn description(o: &Options) -> Result<String> {
    let dest = destination(o)?;
    Ok(format!(
        "{} · {}\n→ {}\n保留引擎上的新标签。{}请确认仓库及引擎可信。",
        o.path,
        o.revision,
        dest,
        if o.authenticated {
            "将向该 Docker 引擎提供仓库凭据。"
        } else {
            "匿名推送。"
        }
    ))
}
async fn verify(e: &Engine, name: &str, digest: &str) -> Result<()> {
    let current = e
        .run(&["image", "inspect", "--format", "{{.Id}}", name], &[])
        .await?;
    if String::from_utf8_lossy(&current.out).trim() != digest {
        return Err("镜像版本变化或本机标签已占用，已停止".into());
    }
    Ok(())
}
const UNKNOWN: &str = "推送未确认，请检查远端版本和引擎标签后再试";
fn pushed(bytes: &[u8]) -> Result<Value> {
    let mut digest = None;
    for line in bytes.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let row: Value = serde_json::from_slice(line).map_err(|_| UNKNOWN)?;
        if row.get("error").is_some() || row.get("errorDetail").is_some() {
            return Err("仓库拒绝推送或上传失败，请核对权限和标签".into());
        }
        if let Some(s) = row["aux"]["Digest"].as_str() {
            check_id(s.strip_prefix("sha256:").ok_or(UNKNOWN)?)?;
            digest = Some(s.to_string());
        }
    }
    Ok(json!({"digest":digest.ok_or(UNKNOWN)?}))
}
pub(super) async fn push(e: &Engine, t: &Target, o: &Options) -> Result<Value> {
    let dest = destination(o)?;
    let login = saved(t, o)?;
    let auth=login.map_or_else(||json!({}),|(username,password)|json!({"username":username,"password":password,"serveraddress":o.name}));
    verify(e, &o.path, &o.revision).await?;
    let tags = e
        .run(
            &["image", "ls", "--format", "{{.ID}}", "--no-trunc", &dest],
            &[],
        )
        .await?;
    if tags.out.is_empty() {
        e.run(&["image", "tag", &o.revision, &dest], &[]).await?;
    }
    verify(e, &dest, &o.revision).await?;
    project_keys::guard(&t.asset.project)?;
    // 凭据只进入 Engine API 请求头，不经过命令行、远端配置文件或 shell。
    let request = Request::post(format!(
        "/v1.44/images/{}/{}/push?tag={}",
        o.name, o.image, o.tag
    ))
    .header("Host", "localhost")
    .header("Connection", "close")
    .header("X-Registry-Auth", URL_SAFE.encode(auth.to_string()))
    .body(Empty::<Bytes>::new())
    .map_err(|_| UNKNOWN)?;
    let (io, bridge) = tokio::io::duplex(65536);
    let (input, output) = tokio::io::split(bridge);
    let transport = e.pipe(
        &["system", "dial-stdio"],
        input,
        output,
        8 * 1024 * 1024,
        600,
    );
    let client = async move {
        let (mut sender, connection) = http1::handshake(TokioIo::new(io))
            .await
            .map_err(|_| UNKNOWN)?;
        let read = async move {
            let response = sender.send_request(request).await.map_err(|_| UNKNOWN)?;
            if !response.status().is_success() {
                return Err("引擎拒绝推送，请检查 API 1.44 兼容性、仓库和权限".into());
            }
            let data = Limited::new(response.into_body(), 8 * 1024 * 1024)
                .collect()
                .await
                .map_err(|_| UNKNOWN)?
                .to_bytes();
            pushed(&data)
        };
        tokio::pin!(read);
        tokio::select! {result=&mut read=>result,_=connection=>read.await}
    };
    tokio::select! {result=client=>result,_=transport=>Err(UNKNOWN.into())}
}
#[test]
fn push_requires_unambiguous_target_and_final_digest() {
    let mut o = Options {
        name: "registry.invalid".into(),
        image: "demo/api".into(),
        path: "local:v1".into(),
        revision: format!("sha256:{}", "a".repeat(64)),
        tag: "v2".into(),
        ..Default::default()
    };
    assert_eq!(destination(&o).unwrap(), "registry.invalid/demo/api:v2");
    for host in ["public", "index.docker.io", "host/path", "foo:0"] {
        o.name = host.into();
        assert!(destination(&o).is_err());
    }
    let stream = json!({"aux":{"Digest":o.revision}}).to_string();
    assert!(pushed(stream.as_bytes()).is_ok());
    assert!(pushed(format!("{stream}\n{}", json!({"error":"private reason"})).as_bytes()).is_err());
    assert!(pushed(b"{}").is_err());
}
