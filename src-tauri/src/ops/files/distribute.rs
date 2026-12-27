// 多机分发逐目标核对预览摘要。配置和二进制包均使用有界流，内容不进入 WebView。
use super::*;
use ring::digest::{Context, SHA256};
use tokio::io::{AsyncRead, AsyncSeekExt, AsyncWrite};
const MAX: u64 = 128 * LIMIT;
const CHANGED: &str = "源文件或目标已变更，请重新预览分发";
async fn copy_hash(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> Result<String> {
    let mut hash = Context::new(&SHA256);
    let mut buf = vec![0u8; 65536];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf).await.map_err(|_| FAILED)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > MAX {
            return Err("分发文件上限为 128 MiB".into());
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n]).await.map_err(|_| FAILED)?;
    }
    output.flush().await.map_err(|_| FAILED)?;
    Ok(format!("{:?}", hash.finish()))
}
async fn version(s: &SftpSession, path: &str) -> Result<String> {
    match s.symlink_metadata(path).await {
        Ok(m) if m.is_regular() && m.size.is_some_and(|n| n <= MAX) => {
            copy_hash(s.open(path).await.map_err(|_| FAILED)?, tokio::io::sink()).await
        }
        Ok(_) => Err("目标类型冲突或超过 128 MiB".into()),
        Err(_) => {
            operations::absent(s, path).await?;
            Ok(String::new())
        }
    }
}
async fn back_up(s: &SftpSession, path: &str, original: &str) -> Result<String> {
    let backup = format!("{path}.opshub-{}.bak", uuid::Uuid::new_v4());
    let mut out = create(s, &backup).await?;
    let input = s.open(path).await.map_err(|_| FAILED)?;
    let copied = copy_hash(input, &mut out).await?;
    out.close().await.map_err(|_| FAILED)?;
    if copied != original
        || version(s, &backup).await? != original
        || version(s, path).await? != original
    {
        return Err("备份核对失败，未写入目标".into());
    }
    Ok(backup)
}
pub(super) async fn run(s: &SftpSession, dir: &Path, r: &Request) -> Result<Value> {
    if !filename(&r.name) {
        return Err(LOCAL.into());
    }
    let file = dir.join(&r.name);
    let meta = fs::symlink_metadata(&file).await.map_err(|_| LOCAL)?;
    if !meta.is_file() || file.canonicalize().map_err(|_| LOCAL)? != file || meta.len() > MAX {
        return Err("只支持 128 MiB 内的本机普通文件".into());
    }
    let mut input = fs::File::open(file).await.map_err(|_| LOCAL)?;
    let source = copy_hash(&mut input, tokio::io::sink()).await?;
    let dest = batch::child(&r.remote, &r.name);
    let current = version(s, &dest).await?;
    if r.action == "distributePreview" {
        let state = if current == source {
            "一致"
        } else if current.is_empty() {
            "新增"
        } else {
            "覆盖"
        };
        return Ok(json!({"state":state,"source":source,"version":current}));
    }
    if current != r.version || source != r.text || current == source {
        return Err(CHANGED.into());
    }
    input.rewind().await.map_err(|_| LOCAL)?;
    let backup = if current.is_empty() {
        String::new()
    } else {
        back_up(s, &dest, &current).await?
    };
    let failure = || {
        if backup.is_empty() {
            "传输未确认，请核对新增文件".to_owned()
        } else {
            format!("写入未确认，原文件已备份至 {backup}")
        }
    };
    let mut out = if backup.is_empty() {
        create(s, &dest).await?
    } else {
        let out = s
            .open_with_flags(&dest, OpenFlags::WRITE)
            .await
            .map_err(|_| FAILED)?;
        out.set_metadata(FileAttributes {
            size: Some(0),
            ..Default::default()
        })
        .await
        .map_err(|_| failure())?;
        out
    };
    let written = copy_hash(input, &mut out).await.map_err(|_| failure())?;
    out.close().await.map_err(|_| failure())?;
    if written != source || version(s, &dest).await.map_err(|_| failure())? != source {
        return Err(failure());
    }
    Ok(json!({"backup":backup}))
}
