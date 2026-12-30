use super::{uuid, Asset, Result};
use crate::{audit, service::Service};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::HashMap,
    io::{Read, Write},
    sync::{Arc, Mutex},
};
use tauri::{ipc::Channel, State};
#[cfg(windows)]
mod plink;

struct Terminal {
    target: uuid::Uuid,
    pid: Option<u32>,
    master: Box<dyn MasterPty + Send>,
    input: std::sync::mpsc::SyncSender<String>,
    kill: Box<dyn ChildKiller + Send + Sync>,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.kill.kill();
    }
}
#[derive(Default, Clone)]
pub struct Sessions(Arc<Mutex<HashMap<String, Terminal>>>);
impl Sessions {
    fn retire(&self, session: &str, pid: Option<u32>) {
        let removed = self.0.lock().ok().and_then(|mut map| {
            if map.get(session)?.pid == pid {
                map.remove(session)
            } else {
                None
            }
        });
        // ClosePseudoConsole 可能等待末尾输出读完，在共享锁外释放。
        drop(removed);
    }
    pub(super) fn active(&self, id: &str) -> Result<bool> {
        let target = uuid(id)?;
        Ok(self
            .0
            .lock()
            .map_err(|_| OFFLINE)?
            .values()
            .any(|s| s.target == target))
    }
}
pub fn program() -> String {
    #[cfg(windows)]
    {
        format!(
            r"{}\System32\OpenSSH\ssh.exe",
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())
        )
    }
    #[cfg(not(windows))]
    {
        "/usr/bin/ssh".into()
    }
}
pub(super) async fn resolve(a: &mut Asset) -> Result<()> {
    if let Some(b) = &a.bastion {
        a.port = b.resolve("ssh").await?;
    }
    Ok(())
}
#[cfg(windows)]
fn plink_command(a: &Asset) -> Result<CommandBuilder> {
    // 只接受刚刚解析过的天玥回环端口。
    if a.host != crate::bastion::LOOPBACK
        || a.port == 0
        || !a.bastion.as_ref().is_some_and(|b| b.is_windows_ssh())
    {
        return Err("请重新选择天玥 SSH 会话".into());
    }
    let program = if a.key_ref.is_empty() {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|root| std::path::PathBuf::from(root).join(r"PuTTY\plink.exe"))
            .find(|path| path.is_file())
            .ok_or("未在 Program Files 下找到 PuTTY 的 plink.exe，请先安装 PuTTY")?
    } else {
        std::env::current_exe()
            .map_err(|_| "找不到应用目录")?
            .with_file_name("plink-0.85.exe")
    };
    let mut cmd = CommandBuilder::new(program);
    cmd.args([
        "-ssh",
        "-2",
        "-noagent",
        "-noshare",
        "-a",
        "-x",
        "-P",
        &a.port.to_string(),
        "-l",
        &a.user,
        crate::bastion::LOOPBACK,
    ]);
    Ok(cmd)
}

fn interactive_command(a: &Asset) -> Result<CommandBuilder> {
    #[cfg(windows)]
    if a.plink {
        return plink_command(a);
    }
    let mut cmd = CommandBuilder::new(program());
    cmd.args(args(a, false));
    Ok(cmd)
}
pub fn args(a: &Asset, batch: bool) -> Vec<String> {
    // 跳过外部配置的代理命令和端口转发，交互会话由用户核对首次指纹。
    let mut opts = vec![
        "-F",
        "none",
        "-o",
        "ConnectTimeout=12",
        "-o",
        "ServerAliveInterval=20",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "PermitLocalCommand=no",
        "-e",
        "none",
    ];
    if batch {
        opts.extend([
            "-T",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "BatchMode=yes",
        ])
    } else {
        opts.extend(["-tt", "-o", "StrictHostKeyChecking=ask"])
    }
    let mut args: Vec<String> = opts.into_iter().map(str::to_owned).collect();
    if let Some(b) = &a.bastion {
        // 不把不同设备的指纹混存在临时回环端口下。
        args.extend(["-o".into(), b.ssh_alias()]);
    }
    args.extend([
        "-p".into(),
        a.port.to_string(),
        "-l".into(),
        a.user.clone(),
        a.host.clone(),
    ]);
    args
}
fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 600),
        rows: rows.clamp(2, 250),
        pixel_width: 0,
        pixel_height: 0,
    }
}
const OFFLINE: &str = "终端已断开";
pub(super) async fn resolve_terminal(
    repo: &crate::repository::Repository,
    a: &mut Asset,
) -> Result<()> {
    #[cfg(windows)]
    if a.plink && !a.key_ref.is_empty() {
        return plink::resolve_saved(repo, a).await;
    }
    #[cfg(not(windows))]
    let _ = repo;
    resolve(a).await
}

#[tauri::command]
pub async fn ssh_open(
    service: State<'_, Service>,
    sessions: State<'_, Sessions>,
    id: String,
    session: String,
    cols: u16,
    rows: u16,
    output: Channel<Vec<u8>>,
) -> Result<Option<crate::bastion::Binding>> {
    let mut a = service.db.asset(&id, "ssh")?;
    let target = uuid(&id)?;
    uuid(&session)?;
    resolve_terminal(&service.db, &mut a).await?;
    let cmd = interactive_command(&a)?;
    #[cfg(windows)]
    let (cmd, login) = if a.plink && !a.key_ref.is_empty() {
        let (cmd, login) = plink::Login::prepare(cmd, &a)?;
        (cmd, Some(login))
    } else {
        (cmd, None)
    };
    let _pid = terminal(
        sessions.inner().clone(),
        target,
        session.clone(),
        cols,
        rows,
        output,
        cmd,
    )?;
    #[cfg(windows)]
    if let Some(login) = login {
        if let Err(error) = login.send(_pid, &a).await {
            let _ = ssh_close(sessions, session);
            return Err(error);
        }
    }
    Ok(a.bastion
        .filter(|b| a.plink && !a.key_ref.is_empty() && b.xshell_target()))
}
#[cfg(all(test, windows))]
mod plink_tests {
    use super::*;
    fn fixture() -> Asset {
        serde_json::from_value(serde_json::json!({
            "kind":"ssh","user":"tester","host":"127.0.0.1","name":"test","env":"dev","plink":true,
            "bastion":{"source":"tianyue-win","gateway":"test","asset":"Xshell","service":"SSH",
                "servicePort":0,"targetId":"a".repeat(64),"session":"a".repeat(64)}
        }))
        .unwrap()
    }
    #[test]
    fn plink_credentials_are_scoped() {
        let mut a = fixture();
        a.key_ref = "reference".into();
        a.check().unwrap();
        assert!(a.public()["hasKey"].as_bool().unwrap());
        assert!(!a.public().to_string().contains("reference"));
        let mut b = a.clone();
        assert!(super::super::managed::same_identity(&a, &b));
        b.user.push('2');
        assert!(!super::super::managed::same_identity(&a, &b));
        b = a.clone();
        b.bastion.as_mut().unwrap().target_id = "b".repeat(64);
        assert!(!super::super::managed::same_identity(&a, &b));
        b = a.clone();
        b.plink = false;
        assert!(b.check().is_err());
        assert!(!super::super::managed::same_identity(&a, &b));
    }

    #[tokio::test]
    #[ignore = "仅使用隔离 SSH fixture 与独立版 Plink"]
    async fn plink_password_fixture() {
        use crate::ops::{managed, save};
        use crate::repository::Repository;
        let (server, password, dir) = managed::tests::fixture();
        let repo = Repository(dir.join(format!("{}.sqlite", uuid::Uuid::new_v4())));
        repo.init().unwrap();
        repo.init_ops().unwrap();
        let mut a = fixture();
        a.project = uuid::Uuid::new_v4().to_string();
        repo.save_project(&a.project, "plink-test", true).unwrap();
        crate::project_keys::init(&repo).unwrap();
        crate::project_keys::unlock_fixture(&a.project);
        let links = managed::Links::default();
        let key = uuid::Uuid::new_v4();
        assert!(save(&links, &repo, a.clone(), key, "bad\nvalue", false).is_err());
        save(&links, &repo, a, key, &password, false).unwrap();
        let saved = repo.asset(&key.to_string(), "ssh").unwrap();
        assert!(!repo
            .ops_inventory()
            .unwrap()
            .to_string()
            .contains(&password));
        let mut changed = saved.clone();
        changed.user.push('2');
        assert!(save(&links, &repo, changed, key, "", false).is_err());
        save(&links, &repo, saved.clone(), key, "", false).unwrap();
        let source = saved;
        let mut copy = fixture();
        copy.project.clone_from(&source.project);
        copy.bastion = Some(
            serde_json::from_value(serde_json::json!({
                "source":"tianyue-win","gateway":"test","asset":"PuTTY","service":"SSH",
                "servicePort":0,"targetId":"b".repeat(64),"session":"b".repeat(64)
            }))
            .unwrap(),
        );
        let password_for = |a: &Asset| crate::ops::plink_copy_secret(&repo, &source.id, a);
        for field in ["user", "project", "env", "id", "plink"] {
            let mut invalid = copy.clone();
            match field {
                "user" => invalid.user.push('2'),
                "project" => invalid.project.push('2'),
                "env" => invalid.env = "prod".into(),
                "id" => invalid.id.clone_from(&source.id),
                _ => invalid.plink = false,
            }
            assert!(password_for(&invalid).is_err());
        }
        let key = uuid::Uuid::new_v4();
        {
            let bytes = password_for(&copy).unwrap();
            save(
                &links,
                &repo,
                copy.clone(),
                key,
                std::str::from_utf8(&bytes).unwrap(),
                false,
            )
            .unwrap();
        }
        let saved = repo.asset(&key.to_string(), "ssh").unwrap();
        assert_ne!(source.key_ref, saved.key_ref);
        assert!(!repo
            .ops_inventory()
            .unwrap()
            .to_string()
            .contains(&password));
        save(
            &links,
            &repo,
            source.clone(),
            uuid(&source.id).unwrap(),
            "",
            true,
        )
        .unwrap();
        assert!(password_for(&copy).is_err());
        // 原主机已忘记密码，继续用副本和隔离的 SSH 服务验证自动登录。
        let mut a = repo.asset(&key.to_string(), "ssh").unwrap();
        a.port = server.port;
        let mut cmd = interactive_command(&a).unwrap();
        cmd.get_argv_mut()[0] = dir.join("plink-0.85.exe").into();
        let pin = server.ssh.unwrap().fingerprint;
        cmd.get_argv_mut().splice(
            1..1,
            ["-batch", "-hostkey", &pin].map(std::ffi::OsString::from),
        );
        let (cmd, login) = plink::Login::prepare(cmd, &a).unwrap();
        assert!(!cmd
            .get_argv()
            .iter()
            .any(|arg| arg.to_string_lossy().contains(&password)));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sessions = Sessions::default();
        let input = sessions.clone();
        let out = Channel::new(move |data| {
            let bytes = data.deserialize::<Vec<u8>>().unwrap();
            // 无 WebView 的测试中模拟 xterm.js 对 ConPTY 初始光标位置查询的应答。
            if bytes.windows(4).any(|s| s == b"\x1b[6n") {
                if let Some(tty) = input.0.lock().unwrap().get(&key.to_string()) {
                    let _ = tty.input.try_send("\x1b[1;1R".into());
                }
            }
            let _ = tx.send(bytes);
            Ok(())
        });
        let pid = terminal(sessions.clone(), key, key.to_string(), 100, 32, out, cmd).unwrap();
        login.send(pid, &a).await.unwrap();
        let mut transcript = Vec::new();
        let mut ended = false;
        while let Ok(Some(bytes)) =
            tokio::time::timeout(std::time::Duration::from_secs(8), rx.recv()).await
        {
            if bytes.is_empty() {
                ended = true;
                break;
            }
            transcript.extend(bytes);
        }
        let text = String::from_utf8_lossy(&transcript);
        assert!(!text.contains(&password));
        assert!(text.contains("fixture-ok"), "{text}");
        assert!(ended && !sessions.active(&key.to_string()).unwrap());
        save(&links, &repo, saved, key, "", true).unwrap();
        assert!(repo
            .asset(&key.to_string(), "ssh")
            .unwrap()
            .key_ref
            .is_empty());
        assert!(crate::project_keys::get(&a.project, managed::STORE, &a.key_ref).is_err());
    }
    #[test]
    fn plink_only_accepts_verified_bastion_routes() {
        let a = Asset {
            kind: "ssh".into(),
            user: "tester".into(),
            name: "test".into(),
            env: "dev".into(),
            host: "127.0.0.1".into(),
            port: 50001,
            plink: true,
            ..Default::default()
        };
        assert!(a.check().is_err());
        assert!(interactive_command(&a).is_err());
        assert!(!serde_json::to_string(&Asset::default())
            .unwrap()
            .contains("plink"));
    }
    #[tokio::test]
    #[ignore = "只校验本机天玥转发和 Plink 参数，不连接"]
    async fn plink_live_args() {
        let mut a: Asset = serde_json::from_value(serde_json::json!({
            "kind":"ssh","user":"tester","host":"127.0.0.1","name":"test","env":"dev","plink":true,
            "bastion":serde_json::to_value(crate::bastion::bastion_sessions("tianyue-win".into(), "ssh".into()).await.unwrap()).unwrap()[0]["binding"]
        })).unwrap();
        a.check().unwrap();
        resolve(&mut a).await.unwrap();
        let cmd = interactive_command(&a).unwrap();
        let args: Vec<_> = cmd.get_argv().iter().map(|s| s.to_string_lossy()).collect();
        assert!(args[0].ends_with("plink.exe"));
        assert_eq!(
            &args[args.len() - 5..],
            ["-P", &a.port.to_string(), "-l", "tester", "127.0.0.1"]
        );
        assert!(!args.iter().any(|v| v.starts_with("-pw")));
    }
}
pub(super) fn terminal(
    state: Sessions,
    target: uuid::Uuid,
    session: String,
    cols: u16,
    rows: u16,
    output: Channel<Vec<u8>>,
    mut cmd: CommandBuilder,
) -> Result<Option<u32>> {
    let mut terminals = state.0.lock().map_err(|_| OFFLINE)?;
    if terminals.contains_key(&session) || terminals.len() >= 16 {
        return Err("终端重复或已达到 16 个会话上限".into());
    }
    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .map_err(|_| "无法创建终端")?;
    let mut reader = pair.master.try_clone_reader().map_err(|_| OFFLINE)?;
    let mut writer = pair.master.take_writer().map_err(|_| OFFLINE)?;

    cmd.env("TERM", "xterm-256color");
    cmd.env("SSH_ASKPASS_REQUIRE", "never");
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|_| "无法启动终端，请检查本机命令行工具")?;
    drop(pair.slave);
    let pid = child.process_id();
    // 远端没有读入时不能阻塞 WebView 线程，也不能持有所有会话共用的锁。
    let (input, rx) = std::sync::mpsc::sync_channel::<String>(128);
    std::thread::spawn(move || {
        for text in rx {
            if writer.write_all(text.as_bytes()).is_err() {
                break;
            }
        }
    });
    terminals.insert(
        session.clone(),
        Terminal {
            target,
            pid,
            master: pair.master,
            input,
            kill: child.clone_killer(),
        },
    );
    drop(terminals);
    audit("ssh_open", target, true);
    // Windows 上子进程退出后 ConPTY 仍持有输出管道。独立等待退出并释放
    // 控制台，使读取线程可以先排空最后一条错误消息，再向前端发送 EOF。
    #[cfg(windows)]
    {
        let owner = state.clone();
        let id = session.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            owner.retire(&id, pid);
        });
    }
    std::thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || output.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
        drop(reader);
        state.retire(&session, pid);
        #[cfg(not(windows))]
        let _ = child.wait();
        let _ = output.send(Vec::new());
        audit("ssh_end", target, true);
    });
    Ok(pid)
}
#[tauri::command]
pub fn ssh_input(sessions: State<Sessions>, session: String, text: String) -> Result<()> {
    if text.len() > 65536 {
        return Err("单次输入不能超过 64 KiB".into());
    }
    sessions
        .0
        .lock()
        .map_err(|_| OFFLINE)?
        .get_mut(&session)
        .ok_or(OFFLINE)?
        .input
        .try_send(text)
        .map_err(|_| "终端输入繁忙或已断开".into())
}
#[tauri::command]
pub fn ssh_resize(sessions: State<Sessions>, session: String, cols: u16, rows: u16) -> Result<()> {
    sessions
        .0
        .lock()
        .map_err(|_| OFFLINE)?
        .get(&session)
        .ok_or(OFFLINE)?
        .master
        .resize(size(cols, rows))
        .map_err(|_| OFFLINE.into())
}
#[tauri::command]
pub fn ssh_close(sessions: State<Sessions>, session: String) -> Result<()> {
    let terminal = sessions.0.lock().map_err(|_| OFFLINE)?.remove(&session);
    drop(terminal);
    Ok(())
}
