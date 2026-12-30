//! 受管 SSH 会话。先核验主机，再认证，终端和工具共用一条已认证的传输连接。
mod remembered;
use super::{ssh, uuid, Asset, Result};
use crate::{audit, repository::Repository, service::Service};
use russh::{
    client,
    keys::PublicKeyOrCertificate,
    keys::{self, HashAlg, PrivateKeyWithHashAlg},
    ChannelMsg,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, State};
use tokio::{sync::mpsc, time::timeout};

pub(crate) const STORE: &str = "dev.datahub.ssh";
const INVALID: &str = "SSH 凭据格式无效";
const KEY_ERROR: &str = "无法解析私钥，请检查格式和口令";
const DENIED: &str = "SSH 认证失败，请检查账号、密码或私钥";
const REQUIRED: &str = "请输入 SSH 密码";
const LOST: &str = "SSH 会话不可用，请重新连接";
const TIMEOUT: &str = "网络超时，请检查主机和端口";
const CHANGED: &str = "主机指纹已变化，已停止认证。请向管理员核实后重新配置主机";
fn handshake_error(error: russh::Error) -> &'static str {
    use russh::Error;
    use std::io::ErrorKind;
    const CLOSED: &str = "SSH 握手期间连接已断开，尚未验证密码。请核对转发端口及原会话状态";
    match error {
        Error::Disconnect | Error::HUP => CLOSED,
        Error::IO(e)
            if matches!(
                e.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::BrokenPipe
                    | ErrorKind::ConnectionAborted
            ) =>
        {
            CLOSED
        }
        Error::NoCommonAlgo { .. } => "SSH 客户端和服务端没有共同支持的算法",
        Error::Version => "未收到有效的 SSH 版本信息，请检查服务端口",
        Error::ConnectionTimeout => TIMEOUT,
        _ => "SSH 握手失败，尚未取得主机指纹",
    }
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Options {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub jump: String,
    pub mode: String,
    pub key_path: String,
    pub remember: bool,
    pub reconnect: bool,
    pub fingerprint: String,
}
impl Options {
    pub fn check(&self) -> Result<()> {
        if !self.jump.is_empty() {
            uuid(&self.jump)?;
        }
        match self.mode.as_str() {
            "password" if self.key_path.is_empty() => Ok(()),
            "key"
                if Path::new(&self.key_path).is_absolute()
                    && !self.key_path.chars().any(char::is_control) =>
            {
                Ok(())
            }
            _ => Err("请选择认证方式和有效私钥".into()),
        }
    }
}
fn same_host(a: &Asset, b: &Asset) -> bool {
    a.ssh.as_ref().map(|o| &o.jump) == b.ssh.as_ref().map(|o| &o.jump)
        && a.host == b.host
        && a.port == b.port
        && a.env == b.env
        && a.project == b.project
        && crate::bastion::same_target(&a.bastion, &b.bastion)
}
pub fn same_identity(a: &Asset, b: &Asset) -> bool {
    same_host(a, b)
        && a.user == b.user
        && ((a.plink && b.plink)
            || matches!((&a.ssh,&b.ssh),(Some(x),Some(y)) if x.mode==y.mode&&x.key_path==y.key_path))
}
pub(super) fn reusable(a: &Asset, b: &Asset) -> bool {
    a.id == b.id
        && a.kind == "ssh"
        && same_identity(a, b)
        && a.key_ref == b.key_ref
        && matches!((&a.ssh,&b.ssh),(Some(x),Some(y)) if !x.fingerprint.is_empty()&&x.fingerprint==y.fingerprint)
}
pub struct Verify {
    pin: String,
    label: String,
    verified: Arc<Mutex<String>>,
}
impl client::Handler for Verify {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let value = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        if let Ok(mut slot) = self.verified.lock() {
            *slot = value.clone();
        }
        if !self.pin.is_empty() {
            return Ok(self.pin == value);
        }
        let prompt = rfd::AsyncMessageDialog::new()
            .set_title("首次连接 · 核对 SSH 主机指纹")
            .set_description(format!(
                "{}\n{}\n请与管理员提供的指纹核对，一致后才可继续认证。",
                self.label, value
            ))
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                "信任并继续".into(),
                "取消".into(),
            ))
            .show()
            .await;
        if matches!(prompt,rfd::MessageDialogResult::Custom(ref s) if s=="信任并继续")
            || prompt == rfd::MessageDialogResult::Ok
        {
            self.pin = value;
            return Ok(true);
        }
        Ok(false)
    }
}
pub struct Transport {
    handle: client::Handle<Verify>,
    // 目标会话持有自动拨号的跳板，最后一个引用关闭时一并释放。
    _hop: Option<Arc<Transport>>,
}
impl std::ops::Deref for Transport {
    type Target = client::Handle<Verify>;
    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}
#[cfg(test)]
pub(super) async fn connect(a: Asset, secret: String) -> Result<(Transport, String)> {
    Links::default().dial(a, secret).await
}
impl Links {
    async fn dial(&self, a: Asset, secret: String) -> Result<(Transport, String)> {
        self.route(a, secret, None).await
    }
    pub(super) async fn routed(
        &self,
        repo: &Repository,
        a: &Asset,
        input: String,
        stored: bool,
    ) -> Result<(Transport, String)> {
        if a.jump().is_empty() {
            return if stored {
                self.login(a, input).await
            } else {
                self.dial(a.clone(), input).await
            };
        }
        let hops = a.jumps(|id| repo.asset(id, "ssh"))?;
        let mut upstream = None;
        let mut pending = vec![];
        for hop in &hops {
            if hop.ssh.as_ref().is_none_or(|o| o.fingerprint.is_empty()) {
                return Err("请先核验跳板机指纹".into());
            }
            if let Some(live) = self.matching(hop)? {
                upstream = Some(live);
                break;
            }
            pending.push(hop);
        }
        for hop in pending.into_iter().rev() {
            let secret = self.passwords.password(hop, String::new()).await?;
            let result = self.route(hop.clone(), secret, upstream).await;
            audit("ssh_jump", uuid(&hop.id)?, result.is_ok());
            if matches!(&result,Err(e) if matches!(e.as_str(), REQUIRED|INVALID|KEY_ERROR|DENIED|CHANGED))
            {
                self.forget(hop)
            }
            upstream = Some(Arc::new(
                result
                    .map_err(|e| {
                        format!("自动连接跳板机 {} 失败，请核对凭据和链路。{e}", hop.name)
                    })?
                    .0,
            ));
        }
        let secret = if stored {
            self.passwords.password(a, input).await?
        } else {
            input
        };
        let result = self.route(a.clone(), secret, upstream).await;
        if stored
            && matches!(&result,Err(e) if matches!(e.as_str(), REQUIRED|INVALID|KEY_ERROR|DENIED|CHANGED))
        {
            self.forget(a)
        }
        result
    }
    async fn route(
        &self,
        mut a: Asset,
        secret: String,
        upstream: Option<Arc<Transport>>,
    ) -> Result<(Transport, String)> {
        ssh::resolve(&mut a).await?;
        self.dial_resolved(a, secret, upstream).await
    }
    async fn dial_resolved(
        &self,
        a: Asset,
        secret: String,
        mut upstream: Option<Arc<Transport>>,
    ) -> Result<(Transport, String)> {
        let cfg = a.ssh.clone().ok_or("请选择密码或指定私钥")?;
        if cfg.mode == "password" && secret.is_empty() {
            return Err(REQUIRED.into());
        }
        if secret.len() > 1024 || secret.contains('\0') {
            return Err(INVALID.into());
        }
        let verified = Arc::new(Mutex::new(String::new()));
        let label = a
            .bastion
            .as_ref()
            .map(|b| b.description())
            .unwrap_or_else(|| format!("{}:{}", a.host, a.port));
        let handler = Verify {
            pin: cfg.fingerprint.clone(),
            label,
            verified: verified.clone(),
        };
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(20));
        config.keepalive_max = 3;
        let config = Arc::new(config);
        let connection = if cfg.jump.is_empty() {
            let socket = timeout(
                Duration::from_secs(12),
                tokio::net::TcpStream::connect((a.host.as_str(), a.port)),
            )
            .await
            .map_err(|_| TIMEOUT)?
            .map_err(|_| "无法连接 SSH 主机，请检查地址和端口")?;
            timeout(
                Duration::from_secs(60),
                client::connect_stream(config, socket, handler),
            )
            .await
        } else {
            // 仅复用已经由用户验证的上游连接，跳板离线时绝不能回落到直连。
            if a.bastion.is_some() || cfg.jump == a.id {
                return Err("跳板机配置冲突".into());
            }
            if upstream.is_none() {
                upstream = self
                    .sessions
                    .lock()
                    .map_err(|_| LOST)?
                    .values()
                    .find(|l| {
                        l.asset.id == cfg.jump
                            && (l.asset.project == a.project
                                || (a.project == super::repository::DEMO_PROJECT_ID
                                    && l.asset.project.is_empty()))
                            && l.asset.env == a.env
                            && l.asset
                                .ssh
                                .as_ref()
                                .is_some_and(|v| v.jump.is_empty() && !v.fingerprint.is_empty())
                            && !l.client.is_closed()
                    })
                    .map(|l| l.client.clone());
            }
            let hop = upstream.as_ref().ok_or("请先连接同项目同环境的跳板机")?;
            let ch = timeout(
                Duration::from_secs(12),
                hop.channel_open_direct_tcpip(a.host.clone(), a.port.into(), "127.0.0.1", 0),
            )
            .await
            .map_err(|_| TIMEOUT)?
            .map_err(|_| "跳板机无法转发到目标主机，请检查权限与地址")?;
            timeout(
                Duration::from_secs(60),
                client::connect_stream(config, ch.into_stream(), handler),
            )
            .await
        }
        .map_err(|_| TIMEOUT)?;
        let fp = verified.lock().map_err(|_| LOST)?.clone();
        let mut handle = connection.map_err(|e| {
            if fp.is_empty() {
                handshake_error(e)
            } else if !cfg.fingerprint.is_empty() && fp != cfg.fingerprint {
                CHANGED
            } else {
                "主机验证已取消或握手失败"
            }
        })?;
        if fp.is_empty() {
            return Err("未取得主机指纹".into());
        }
        let auth = async {
            if cfg.mode == "key" {
                let key = tokio::task::spawn_blocking(move || {
                    let m = std::fs::metadata(&cfg.key_path).map_err(|_| "无法读取所选私钥")?;
                    if !m.is_file() || m.len() > 1024 * 1024 {
                        return Err("私钥文件无效");
                    }
                    keys::load_secret_key(
                        &cfg.key_path,
                        (!secret.is_empty()).then_some(secret.as_str()),
                    )
                    .map_err(|_| KEY_ERROR)
                })
                .await
                .map_err(|_| "私钥加载失败")??;
                let hash = handle
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|_| LOST)?
                    .flatten();
                handle
                    .authenticate_publickey(a.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                    .await
                    .map_err(|_| LOST)
            } else {
                handle
                    .authenticate_password(a.user, secret)
                    .await
                    .map_err(|_| LOST)
            }
        };
        if !timeout(Duration::from_secs(15), auth)
            .await
            .map_err(|_| TIMEOUT)??
            .success()
        {
            return Err(DENIED.into());
        }
        Ok((
            Transport {
                handle,
                _hop: upstream,
            },
            fp,
        ))
    }
}
#[tauri::command]
pub async fn ssh_key_file() -> Result<Option<String>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("选择 SSH 私钥（不复制文件）")
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let p = file.path();
    if !p.is_file() || p.extension().is_some_and(|x| x == "pub") {
        return Err("请选择私钥文件".into());
    }
    Ok(Some(p.to_str().ok_or("文件路径无效")?.to_owned()))
}
// 禁止用表单提供的指纹替代已绑定的指纹，也不将旧凭据发送到新目标。
pub async fn prepare(
    links: &Links,
    repo: &Repository,
    a: &mut Asset,
    secret: &str,
    forget: bool,
    tested: Option<&Asset>,
) -> Result<()> {
    if a.kind != "ssh" {
        return Err("资源类型错误".into());
    }
    a.check()?;
    if a.plink {
        return Err("请在 Plink 交互终端中核对主机指纹并登录".into());
    }
    let old = if a.id.is_empty() {
        repo.require_project(&a.project)?;
        None
    } else {
        let prev = repo.asset(&a.id, "ssh")?;
        if a.project != prev.project || a.env != prev.env {
            return Err("项目或环境已变化".into());
        }
        Some(prev)
    };
    if a.ssh.is_none() {
        let mut target = a.clone();
        ssh::resolve(&mut target).await?;
        let mut cmd = tokio::process::Command::new(ssh::program());
        cmd.args(ssh::args(&target, true))
            .arg("true")
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let status = timeout(Duration::from_secs(15), cmd.status())
            .await
            .map_err(|_| TIMEOUT)?
            .map_err(|_| "无法启动 OpenSSH")?;
        return if status.success() {
            Ok(())
        } else {
            Err("系统免交互认证失败。请先在终端核对指纹，并确认默认密钥或 Agent 可用".into())
        };
    }
    let pin = old
        .as_ref()
        .filter(|p| same_host(a, p))
        .and_then(|p| p.ssh.as_ref())
        .or_else(|| {
            tested
                .filter(|p| p.id == a.id && same_identity(a, p))
                .and_then(|p| p.ssh.as_ref())
        })
        .map(|o| o.fingerprint.clone())
        .unwrap_or_default();
    a.ssh.as_mut().unwrap().fingerprint = pin;
    let previous = old.as_ref().filter(|p| !forget && same_identity(a, p));
    let (handle, fp) = match previous {
        Some(host) => links.routed(repo, host, secret.to_owned(), true).await?,
        None => links.routed(repo, a, secret.to_owned(), false).await?,
    };
    a.ssh.as_mut().unwrap().fingerprint = fp;
    let _ = handle
        .disconnect(russh::Disconnect::ByApplication, "", "")
        .await;
    Ok(())
}
// 仅复用本次测试已核对过的主机指纹。保存时仍重新验证登录，不缓存密码。
#[derive(Default)]
pub struct Tested(Mutex<Option<(Instant, Asset)>>);
impl Tested {
    pub fn take(&self) -> Option<Asset> {
        self.0
            .lock()
            .ok()?
            .take()
            .filter(|(start, _)| start.elapsed() < Duration::from_secs(300))
            .map(|(_, a)| a)
    }
}
#[tauri::command]
pub async fn ssh_test(
    links: State<'_, Links>,
    tested: State<'_, Tested>,
    service: State<'_, Service>,
    mut asset: Asset,
    secret: String,
    forget: bool,
) -> Result<String> {
    let id = if asset.id.is_empty() {
        uuid::Uuid::new_v4()
    } else {
        uuid(&asset.id)?
    };
    let previous = tested.take();
    let result = prepare(
        &links,
        &service.db,
        &mut asset,
        &secret,
        forget,
        previous.as_ref(),
    )
    .await;
    audit("ssh_test", id, result.is_ok());
    result?;
    if asset.ssh.is_some() {
        *tested.0.lock().map_err(|_| LOST)? = Some((Instant::now(), asset.clone()));
    }
    Ok(asset.ssh.map(|o| o.fingerprint).unwrap_or_default())
}

enum Input {
    Keys(String),
    Size(u32, u32),
    Close,
}
pub struct Live {
    pub asset: Asset,
    pub client: Arc<Transport>,
    input: mpsc::Sender<Input>,
    pub root: Mutex<Option<std::path::PathBuf>>,
    pub(super) forwards: super::tunnel::Forwards,
}
#[derive(Clone, Default)]
pub struct Links {
    sessions: Arc<Mutex<HashMap<String, Arc<Live>>>>,
    passwords: Arc<remembered::Remembered>,
    // Plink 有自己的主机密钥缓存。内置 SSH 单独核对，只在本次运行内复用。
    tianyue_pins: Arc<Mutex<HashMap<String, Asset>>>,
}
impl Links {
    fn management_asset(&self, source: &Asset) -> Result<Asset> {
        source.check()?;
        if !source.plink || !source.bastion.as_ref().is_some_and(|b| b.is_windows_ssh()) {
            return Err("请选择天玥 SSH 主机".into());
        }
        let mut a = source.clone();
        a.plink = false;
        a.ssh = Some(Options {
            mode: "password".into(),
            remember: !a.key_ref.is_empty(),
            ..Default::default()
        });
        if let Some(known) = self.tianyue_pins.lock().map_err(|_| LOST)?.get(&a.id) {
            if same_identity(&a, known) && a.key_ref == known.key_ref {
                a.ssh.clone_from(&known.ssh);
            }
        }
        a.check()?;
        Ok(a)
    }
    async fn tianyue_login(
        &self,
        repo: &Repository,
        a: &mut Asset,
        input: String,
    ) -> Result<Transport> {
        if !a.plink || !a.key_ref.is_empty() && !input.is_empty() {
            return Err("天玥登录配置已变化，请刷新后重试".into());
        }
        ssh::resolve_terminal(repo, a).await?;
        // 保留逻辑主机的端口 0，临时端口仅用于本次 TCP 连接。
        let port = std::mem::take(&mut a.port);
        let mut host = self.management_asset(a)?;
        let password = if host.key_ref.is_empty() {
            input
        } else {
            remembered::read(&host.project, host.key_ref.clone())?.to_string()
        };
        let client = self.management_dial(&mut host, port, password).await?;
        *a = host;
        Ok(client)
    }
    async fn management_dial(
        &self,
        host: &mut Asset,
        port: u16,
        password: String,
    ) -> Result<Transport> {
        let mut endpoint = host.clone();
        endpoint.port = port;
        let (client, fp) = self.dial_resolved(endpoint, password, None).await?;
        host.ssh.as_mut().ok_or(INVALID)?.fingerprint = fp;
        let mut pins = self.tianyue_pins.lock().map_err(|_| LOST)?;
        if let Some(known) = pins.get(&host.id) {
            if same_identity(host, known) && host.key_ref == known.key_ref && !reusable(host, known)
            {
                return Err(CHANGED.into());
            }
        }
        pins.insert(host.id.clone(), host.clone());
        Ok(client)
    }
    pub(super) fn active(&self, id: &str) -> Result<bool> {
        Ok(self
            .sessions
            .lock()
            .map_err(|_| LOST)?
            .values()
            .any(|s| s.asset.id == id || s.asset.via == id || s.asset.jump() == id))
    }
    pub(super) fn forget(&self, host: &Asset) {
        self.passwords.forget(host);
    }

    pub(super) async fn login(&self, host: &Asset, input: String) -> Result<(Transport, String)> {
        let secret = self.passwords.password(host, input).await?;
        let result = self.dial(host.clone(), secret).await;
        // 网络中断后自动重连仍可复用。认证失败和指纹异常时丢弃原凭据。
        if matches!(&result, Err(e) if matches!(e.as_str(), REQUIRED | INVALID | KEY_ERROR | DENIED | CHANGED))
        {
            self.forget(host);
        }
        result
    }

    pub(super) fn matching(&self, a: &Asset) -> Result<Option<Arc<Transport>>> {
        Ok(self
            .sessions
            .lock()
            .map_err(|_| LOST)?
            .values()
            .find(|l| reusable(&l.asset, a) && !l.client.is_closed())
            .map(|l| l.client.clone()))
    }
    pub fn get(&self, id: &str) -> Result<Arc<Live>> {
        let live = self.session(id)?;
        if live.asset.kind != "ssh" {
            return Err(LOST.into());
        }
        Ok(live)
    }
    fn session(&self, id: &str) -> Result<Arc<Live>> {
        self.sessions
            .lock()
            .map_err(|_| LOST)?
            .get(id)
            .cloned()
            .ok_or(LOST.into())
    }
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    Data(Vec<u8>),
    End(bool),
}
#[tauri::command]
#[allow(clippy::too_many_arguments)] // 保留原 IPC 参数形状，tmux 为可选项。
pub async fn ssh_connect(
    service: State<'_, Service>,
    links: State<'_, Links>,
    id: String,
    session: String,
    size: [u32; 2],
    secret: String,
    tmux: Option<bool>,
    management: Option<bool>,
    output: Channel<Event>,
) -> Result<Option<(crate::bastion::Binding, String)>> {
    uuid(&session)?;
    let target = uuid(&id)?;
    let mut a = service.db.asset(&id, "ssh")?;
    let result = if management == Some(true) {
        links.tianyue_login(&service.db, &mut a, secret).await
    } else {
        if a.ssh.as_ref().is_none_or(|o| o.fingerprint.is_empty()) {
            return Err("请编辑主机并验证指纹".into());
        }
        links
            .routed(&service.db, &a, secret, true)
            .await
            .map(|(client, _)| client)
    };
    audit("ssh_connect", target, result.is_ok());
    let handle = result?;
    let route = if management == Some(true) {
        Some((
            a.bastion.clone().ok_or(INVALID)?,
            a.ssh.as_ref().ok_or(INVALID)?.fingerprint.clone(),
        ))
    } else {
        None
    };
    terminal(
        links.inner().clone(),
        a,
        Arc::new(handle),
        session,
        size,
        output,
        tmux.unwrap_or(false).then(|| {
            format!(
                "tmux new-session -A -s opshub_{} || echo 'tmux unavailable'",
                target.simple()
            )
        }),
    )
    .await?;
    Ok(route)
}
pub(super) async fn terminal(
    registry: Links,
    a: Asset,
    handle: Arc<Transport>,
    session: String,
    size: [u32; 2],
    output: Channel<Event>,
    command: Option<String>,
) -> Result<()> {
    let target = uuid(&a.id)?;
    let channel = timeout(Duration::from_secs(12), async {
        let channel = handle.channel_open_session().await?;
        channel
            .request_pty(
                true,
                "xterm-256color",
                size[0].clamp(2, 600),
                size[1].clamp(2, 250),
                0,
                0,
                &[],
            )
            .await?;
        if let Some(cmd) = command {
            channel.exec(true, cmd).await?;
        } else {
            channel.request_shell(true).await?;
        }
        Ok::<_, russh::Error>(channel)
    })
    .await
    .map_err(|_| TIMEOUT)?
    .map_err(|_| "无法打开远程终端")?;
    let (input, mut rx) = mpsc::channel(128);
    let client = handle;
    {
        let mut map = registry.sessions.lock().map_err(|_| LOST)?;
        if map.contains_key(&session) || map.len() >= 16 {
            return Err("SSH 会话重复或已达 16 个上限".into());
        }
        map.insert(
            session.clone(),
            Arc::new(Live {
                asset: a,
                client: client.clone(),
                input,
                root: Mutex::new(None),
                forwards: Mutex::new(Some(Vec::new())),
            }),
        );
    }
    let (mut reader, writer) = channel.split();
    tokio::spawn(async move {
        let mut clean = false;
        loop {
            tokio::select! {
                msg = reader.wait() => match msg {
                    Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                        if output.send(Event::Data(data.to_vec())).is_err() {
                            clean = true;
                            break;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } |
                         ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof) => {
                        clean = true;
                        break;
                    }
                    None => break,
                    _ => {}
                },
                event = rx.recv() => {
                    let send = match event {
                        Some(Input::Keys(data)) => timeout(Duration::from_secs(10), writer.data_bytes(data)).await,
                        Some(Input::Size(x, y)) => timeout(Duration::from_secs(10), writer.window_change(x, y, 0, 0)).await,
                        _ => { clean = true; break; }
                    };
                    if !matches!(send, Ok(Ok(()))) { break; }
                }
            }
        }
        if let Ok(mut map) = registry.sessions.lock() {
            if let Some(live) = map.remove(&session) {
                if let Ok(mut state) = live.forwards.lock() {
                    state.take();
                }
            }
        }
        let _ = output.send(Event::End(!clean));
        // 其他通道仍可能在传输文件或读取日志，关闭当前 PTY 即可。
        let _ = writer.eof().await;
        // 让服务端先处理 EOF 并回收会话。对不响应 EOF 的 shell 仅关闭该通道。
        if timeout(Duration::from_millis(500), async {
            while let Some(msg) = reader.wait().await {
                if matches!(msg, ChannelMsg::Close) {
                    break;
                }
            }
        })
        .await
        .is_err()
        {
            let _ = writer.close().await;
        }
        drop(client);
        audit("ssh_end", target, true);
    });
    Ok(())
}
#[tauri::command]
pub fn ssh_interact(
    links: State<Links>,
    session: String,
    text: Option<String>,
    size: Option<[u32; 2]>,
    close: bool,
) -> Result<()> {
    let live = links.session(&session)?;
    let event = match (close, text, size) {
        (true, _, _) => Input::Close,
        (_, Some(t), _) if t.len() <= 65536 => Input::Keys(t),
        (_, _, Some([x, y])) => Input::Size(x.clamp(2, 600), y.clamp(2, 250)),
        _ => return Err("单次输入不能超过 64 KiB".into()),
    };
    live.input
        .try_send(event)
        .map_err(|_| "SSH 终端繁忙或已断开".into())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(crate) fn fixture() -> (Asset, String, std::path::PathBuf) {
        let dir = std::path::PathBuf::from(
            std::env::var("OPSHUB_SSH_FIXTURE").expect("需指定本机隔离 SSH 测试目录"),
        );
        let data = std::fs::read_to_string(dir.join("fixture")).unwrap();
        let mut lines = data.lines();
        let a = Asset {
            kind: "ssh".into(),
            name: "fixture".into(),
            env: "dev".into(),
            host: "127.0.0.1".into(),
            user: "tester".into(),
            port: lines.next().unwrap().parse().unwrap(),
            ssh: Some(Options {
                mode: "password".into(),
                fingerprint: lines.next().unwrap().into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        (a, lines.next().unwrap().into(), dir)
    }
    #[test]
    fn disconnect_is_not_an_algorithm_error() {
        assert!(handshake_error(russh::Error::Disconnect).contains("尚未验证密码"));
        assert!(handshake_error(russh::Error::Version).contains("版本信息"));
    }
    #[test]
    fn credentials_bound_to_target() {
        let a = Asset {
            ssh: Some(Options {
                mode: "password".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut b = a.clone();
        b.port = 22;
        assert!(!same_identity(&a, &b));
        b = a.clone();
        b.user = "other".into();
        assert!(!same_identity(&a, &b));
        b = a.clone();
        b.ssh.as_mut().unwrap().mode = "key".into();
        assert!(!same_identity(&a, &b));
    }
    #[cfg(windows)]
    fn plink_asset() -> Asset {
        serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4().to_string(),"project":uuid::Uuid::new_v4().to_string(),
            "name":"test","kind":"ssh","env":"dev","user":"tester","host":"127.0.0.1","port":0,
            "plink":true,"bastion":{"source":"tianyue-win","gateway":"Bastion","asset":"PuTTY",
                "service":"SSH","servicePort":0,"targetId":"a".repeat(64),"session":"a".repeat(64)}
        }))
        .unwrap()
    }
    #[cfg(windows)]
    #[test]
    fn management_pin_is_scoped_to_verified_identity() {
        let links = Links::default();
        let source = plink_asset();
        let mut host = links.management_asset(&source).unwrap();
        host.ssh.as_mut().unwrap().fingerprint = "verified".into();
        links
            .tianyue_pins
            .lock()
            .unwrap()
            .insert(host.id.clone(), host.clone());
        assert!(reusable(&links.management_asset(&source).unwrap(), &host));
        assert!(source.plink && source.ssh.is_none());
        let mut changed_route = source.clone();
        let binding = changed_route.bastion.as_mut().unwrap();
        binding.target_id = "b".repeat(64);
        for changed in [
            Asset {
                user: "other".into(),
                ..source.clone()
            },
            Asset {
                env: "prod".into(),
                ..source.clone()
            },
            Asset {
                project: uuid::Uuid::new_v4().to_string(),
                ..source.clone()
            },
            Asset {
                key_ref: "new".into(),
                ..source.clone()
            },
            changed_route,
        ] {
            if let Ok(asset) = links.management_asset(&changed) {
                assert!(asset.ssh.unwrap().fingerprint.is_empty());
            }
        }
        assert!(links.management_asset(&host).is_err());
    }
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "仅使用隔离 SSH 测试服务"]
    async fn ssh_fixture_tianyue_tools() {
        let (server, password, _) = fixture();
        let source = plink_asset();
        let links = Links::default();
        let mut asset = links.management_asset(&source).unwrap();
        asset.ssh.as_mut().unwrap().fingerprint = server.ssh.unwrap().fingerprint;
        let client = links
            .management_dial(&mut asset, server.port, password)
            .await
            .unwrap();
        assert!(reusable(&links.management_asset(&source).unwrap(), &asset));
        assert_eq!(asset.port, 0);
        let session = uuid::Uuid::new_v4().to_string();
        terminal(
            links.clone(),
            asset,
            Arc::new(client),
            session.clone(),
            [90, 24],
            Channel::new(|_| Ok(())),
            None,
        )
        .await
        .unwrap();
        let live = links.get(&session).unwrap();
        let files = super::super::files::open(&live.client).await.unwrap();
        assert!(files.read_dir("/").await.unwrap().next().is_some());
        let reply = super::super::tools::execute(&live.client, "printf fixture-ok", 8)
            .await
            .unwrap();
        assert_eq!(reply["output"], "fixture-ok\n");
        let forwards = super::super::tunnel::manage(&live, "forwardList", "")
            .await
            .unwrap();
        assert_eq!(forwards, serde_json::json!([]));
        live.input.send(Input::Close).await.unwrap();
        timeout(Duration::from_secs(3), async {
            while links.get(&session).is_ok() {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    #[ignore]
    async fn ssh_fixture_auth() {
        let (a, secret, dir) = fixture();
        let mut b = a.clone();
        b.ssh.as_mut().unwrap().fingerprint.push('!');
        assert!(matches!(connect(b,secret.clone()).await,Err(err) if err==CHANGED));
        assert!(connect(a.clone(), String::new()).await.is_err());
        let (handle, _) = connect(a.clone(), secret.clone()).await.unwrap();
        let mut shell = handle.channel_open_session().await.unwrap();
        shell
            .request_pty(true, "xterm", 80, 24, 0, 0, &[])
            .await
            .unwrap();
        shell.request_shell(true).await.unwrap();
        timeout(Duration::from_secs(6), async {
            loop {
                match shell.wait().await {
                    Some(ChannelMsg::Data { data }) => {
                        assert!(data.starts_with(b"terminal-ready"));
                        break;
                    }
                    None => panic!("未启动 shell"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        shell.data_bytes("exit\n").await.unwrap();
        let mut key = a;
        let o = key.ssh.as_mut().unwrap();
        o.mode = "key".into();
        o.key_path = dir.join("client").to_str().unwrap().into();
        assert!(connect(key, secret).await.is_ok());
    }
}
#[cfg(test)]
mod docker_tests {
    use super::*;
    #[tokio::test]
    #[ignore]
    async fn ssh_fixture_docker_uses_live_terminal() {
        use crate::ops::engine::{Engine, Pool};
        let (mut asset, password, _) = super::tests::fixture();
        asset.id = uuid::Uuid::new_v4().to_string();
        let client = Arc::new(connect(asset.clone(), password).await.unwrap().0);
        let registry = Links::default();
        let session = uuid::Uuid::new_v4().to_string();
        terminal(
            registry.clone(),
            asset.clone(),
            client.clone(),
            session.clone(),
            [80, 24],
            Channel::new(|_| Ok(())),
            None,
        )
        .await
        .unwrap();
        let mut next = asset.clone();
        next.id = uuid::Uuid::new_v4().to_string();
        next.ssh.as_mut().unwrap().jump = asset.id.clone();
        let (_, password, _) = super::tests::fixture();
        assert!(Links::default()
            .dial(next.clone(), password.clone())
            .await
            .is_err());
        let (h, _) = registry.dial(next.clone(), password.clone()).await.unwrap();
        assert!(!h.is_closed());
        next.env = "other".into();
        assert!(registry.dial(next, password).await.is_err());
        let pooled = Pool::default()
            .open(Some(&asset), &registry, String::new())
            .await
            .unwrap();
        assert!(matches!(&pooled,Engine::Managed(c) if Arc::ptr_eq(c,&client)));
        // 只走隔离的回环服务器，验证检测复用通道，且不会关闭原终端。
        let dir = tempfile::tempdir().unwrap();
        let mut service = crate::tests::service();
        service.db = crate::repository::Repository(dir.path().join("fixture.sqlite"));
        service.links = registry.clone();
        service.db.init().unwrap();
        service.db.init_ops().unwrap();
        asset.project = "builtin:demo".into();
        service.db.store_asset(&mut asset, None).unwrap();
        let mut docker = Asset {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "docker".into(),
            name: "fixture".into(),
            env: "dev".into(),
            via: asset.id.clone(),
            project: "builtin:demo".into(),
            ..Default::default()
        };
        service.db.store_asset(&mut docker, None).unwrap();
        crate::ops::health::probe(&service, "", "dev", &asset.id, "ssh")
            .await
            .unwrap();
        crate::ops::health::probe(&service, "", "dev", &docker.id, "docker")
            .await
            .unwrap();
        assert!(registry.get(&session).is_ok());
        let mut other = asset.clone();
        other.env = "prod".into();
        assert!(registry.matching(&other).unwrap().is_none());
        registry
            .get(&session)
            .unwrap()
            .input
            .send(Input::Close)
            .await
            .unwrap();
        timeout(Duration::from_secs(5), async {
            while registry.get(&session).is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(pooled.run(&["ps"], &[]).await.unwrap().out, b"fixture-ok\n");
    }
}
