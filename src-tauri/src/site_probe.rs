//! 仅检查用户明确启用的 HTTP(S) 地址，禁止自动跳转或传递认证信息。
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn endpoint(input: &str) -> Result<url::Url, String> {
    let err = "只接受无账号、查询参数和片段的 HTTP(S) 地址";
    let u = url::Url::parse(input).map_err(|_| err)?;
    if input.len() > 1024
        || !matches!(u.scheme(), "https" | "http")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.port() == Some(0)
    {
        return Err(err.into());
    }
    Ok(u)
}

#[tauri::command]
pub async fn site_probe(project: String, env: String, address: String) -> Result<Value, String> {
    crate::project_keys::guard(&project)?;
    if !matches!(env.as_str(), "local" | "dev" | "prod") {
        return Err("环境无效".into());
    }
    let url = endpoint(&address)?;
    let data = measure(url).await?;
    crate::project_keys::guard(&project)?;
    Ok(data)
}
async fn measure(url: url::Url) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .tls_info(true)
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化网站检查")?;
    let now = Instant::now();
    let result = client.get(url).send().await;
    let ms = now.elapsed().as_millis();
    let Ok(response) = result else {
        return Ok(json!({"code":0,"ms":ms}));
    };
    let expiry = response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|i| i.peer_certificate())
        .and_then(|bytes| x509_parser::parse_x509_certificate(bytes).ok())
        .map(|(_, cert)| cert.validity().not_after.timestamp() * 1000);
    Ok(json!({"code":response.status().as_u16(),"ms":ms,"expiry":expiry}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn local_redirect_does_not_forward_or_return_body() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            // Windows 关闭仍有未读数据的套接字时可能发送 RST，先消费完整的 GET 请求头。
            let mut request = BufReader::new((&mut socket).take(8192)).lines();
            let first = request.next_line().await.unwrap().unwrap();
            assert!(first.starts_with("GET /health HTTP/"));
            while !request.next_line().await.unwrap().unwrap().is_empty() {}
            socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 7\r\nConnection: close\r\n\r\nprivate").await.unwrap();
            socket.shutdown().await.unwrap();
        });
        let data = measure(endpoint(&format!("http://{address}/health")).unwrap())
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(data["code"], 302);
        assert!(data["expiry"].is_null());
        assert!(!data.to_string().contains("private"));
    }
    #[test]
    fn only_explicit_http_targets() {
        for s in [
            "file:///tmp/test",
            "https://u:p@localhost",
            "https://localhost/?x=1",
            "http://localhost/#section",
            "ssh://example.invalid",
        ] {
            assert!(endpoint(s).is_err());
        }
        assert!(endpoint("https://example.invalid/health").is_ok());
    }
}
