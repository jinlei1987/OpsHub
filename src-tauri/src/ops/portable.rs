use super::{
    audit, json, project_keys,
    repository::portable::{export, Package},
    Result, Service, State, Uuid, Value,
};
use crate::project_keys::portable::LIMIT;
use std::{
    io::{Read, Write},
    path::Path,
    sync::Mutex,
    time::Instant,
};
use zeroize::Zeroizing;

const FAIL: &str = "无法处理项目包，请检查文件和权限";
const STALE: &str = "预览已过期，请重新选择项目包";
struct Selection {
    ticket: Uuid,
    created: Instant,
    data: Vec<u8>,
}
#[derive(Default)]
pub(crate) struct Preview(Mutex<Option<Selection>>);
fn valid(path: &Path) -> Result<()> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ohproject"))
    {
        Ok(())
    } else {
        Err("请选择 .ohproject 项目包".into())
    }
}
fn dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new().add_filter("OpsHub 加密项目", &["ohproject"])
}
#[tauri::command]
pub async fn project_export(
    service: State<'_, Service>,
    project: String,
    passphrase: String,
    password: Option<String>,
) -> Result<Option<Value>> {
    let passphrase = Zeroizing::new(passphrase);
    let password = password.map(Zeroizing::new);
    let Some(file) = dialog().set_file_name("OpsHub.ohproject").save_file().await else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    let repo = crate::repository::Repository(service.db.0.clone());
    let target = Uuid::parse_str(&project).unwrap_or_default();
    let result = tauri::async_runtime::spawn_blocking(move || {
        valid(&path)?;
        if password
            .as_ref()
            .is_some_and(|v| v.as_str() == passphrase.as_str())
        {
            return Err("请使用不同于项目密码的独立口令".into());
        }
        let pack = export(
            &repo,
            project_keys::live()?,
            &project,
            password.as_ref().map(|v| v.as_str()),
        )?;
        let data = pack.pack(&passphrase)?;
        let mut temp =
            tempfile::NamedTempFile::new_in(path.parent().ok_or(FAIL)?).map_err(|_| FAIL)?;
        temp.write_all(&data).map_err(|_| FAIL)?;
        temp.as_file().sync_all().map_err(|_| FAIL)?;
        temp.persist_noclobber(&path)
            .map_err(|_| "无法写入或文件已存在，请换一个文件名")?;
        Ok(Some(pack.summary()))
    })
    .await
    .map_err(|_| FAIL)?;
    audit(
        if result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(|v| v["credentials"] != 0)
        {
            "project_export_secrets"
        } else {
            "project_export"
        },
        target,
        result.is_ok(),
    );
    result
}
#[tauri::command]
pub async fn project_preview(
    preview: State<'_, Preview>,
    passphrase: String,
) -> Result<Option<Value>> {
    let passphrase = Zeroizing::new(passphrase);
    let Some(file) = dialog().pick_file().await else {
        return Ok(None);
    };
    let (summary, data) = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        valid(file.path())?;
        let meta = std::fs::symlink_metadata(file.path()).map_err(|_| FAIL)?;
        if !meta.is_file() || meta.len() > LIMIT as u64 {
            return Err("请选择 16 MiB 以内的项目包".into());
        }
        let mut data = vec![];
        std::fs::File::open(file.path())
            .map_err(|_| FAIL)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| FAIL)?;
        Ok((Package::unpack(&passphrase, &data)?.summary(), data))
    })
    .await
    .map_err(|_| FAIL)??;
    // 只缓存已预览的密文，提交时不重新打开可能已被替换的源文件。
    let ticket = Uuid::new_v4();
    *preview.0.lock().map_err(|_| FAIL)? = Some(Selection {
        ticket,
        data,
        created: Instant::now(),
    });
    Ok(Some(json!({"ticket":ticket.to_string(),"summary":summary})))
}
#[tauri::command]
pub async fn project_import(
    preview: State<'_, Preview>,
    ticket: String,
    passphrase: String,
    name: String,
    password: String,
) -> Result<Value> {
    let passphrase = Zeroizing::new(passphrase);
    let password = Zeroizing::new(password);
    if passphrase.as_str() == password.as_str() {
        return Err("新项目密码不能与项目包口令相同".into());
    }
    let ticket = Uuid::parse_str(&ticket).map_err(|_| STALE)?;
    let data = preview
        .0
        .lock()
        .map_err(|_| FAIL)?
        .as_ref()
        .filter(|s| s.ticket == ticket && s.created.elapsed().as_secs() < 600)
        .ok_or(STALE)?
        .data
        .clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        Package::unpack(&passphrase, &data)?.install(project_keys::live()?, &name, &password)
    })
    .await
    .map_err(|_| FAIL)?;
    audit(
        "project_import_package",
        result
            .as_ref()
            .ok()
            .and_then(|v| v["id"].as_str())
            .and_then(|v| Uuid::parse_str(v).ok())
            .unwrap_or_default(),
        result.is_ok(),
    );
    if result.is_ok() {
        if let Ok(mut slot) = preview.0.lock() {
            if slot.as_ref().is_some_and(|s| s.ticket == ticket) {
                *slot = None;
            }
        }
    }
    result
}
