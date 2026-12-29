//! Plink 专用的一次性本机管道。密码不经过命令行、临时文件或终端输入。
use super::{Asset, CommandBuilder, Result};
use ring::digest::{digest, SHA256};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::Duration,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use zeroize::Zeroizing;

const INVALID: &str = "请在 OpsHub 程序目录安装官方 Windows x64 版 plink-0.85.exe，或取消记住密码";
const FAILED: &str = "Plink 密码通道不可用，已停止自动登录";
const HASH: &str = "969f36879d5716aa1a9811f43a6a6510e8f08372dbeb9695b810b9c776f39c75";

pub(super) async fn resolve_saved(
    repo: &crate::repository::Repository,
    a: &mut Asset,
) -> Result<()> {
    use crate::bastion::bastion_sessions;
    let saved = a.bastion.as_ref().ok_or(FAILED)?;
    let scan = || bastion_sessions("tianyue-win".into(), "ssh".into());
    let mut rows = scan().await?;
    let upgrade = saved.xshell_upgrade(&rows, &a.name, &a.user)?;
    if let Some((next, confirm)) = upgrade {
        if confirm {
            let answer = rfd::AsyncMessageDialog::new()
                .set_title("首次绑定天玥主机")
                .set_description(next.xshell_prompt(&a.user))
                .set_buttons(rfd::MessageButtons::OkCancelCustom(
                    "确认绑定并登录".into(),
                    "取消".into(),
                ))
                .show()
                .await;
            if !matches!(answer, rfd::MessageDialogResult::Custom(ref s) if s == "确认绑定并登录")
                && answer != rfd::MessageDialogResult::Ok
            {
                return Err("已取消绑定，未使用已保存的密码".into());
            }
            rows = scan().await?;
        }
        let (_, current) = next.xshell_route(&rows)?;
        if current != next {
            return Err("天玥会话已变化，请重新连接".into());
        }
        let old = a.clone();
        a.bastion = Some(next);
        a.check()?;
        crate::project_keys::guard(&a.project)?;
        // 保持原项目、账号和加密引用，只对未被并发编辑的原记录更新绑定。
        repo.store_asset_secret(a, Some(&old), super::super::managed::STORE, None)?;
    }
    let binding = a.bastion.as_ref().ok_or(FAILED)?;
    let (port, current) = binding.xshell_route(&rows)?;
    if current.xshell_target() {
        if !current.xshell_account(&a.user) {
            return Err("Xshell 账号与已保存的 SSH 账号不同，已停止自动登录".into());
        }
        a.bastion = Some(current);
    }
    a.port = port;
    Ok(())
}

pub(super) struct Login {
    _program: File,
    pipe: NamedPipeServer,
}

impl Login {
    pub(super) fn prepare(mut cmd: CommandBuilder, a: &Asset) -> Result<(CommandBuilder, Self)> {
        // 从校验到启动期间禁止替换或写入可执行文件。
        let mut program = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&cmd.get_argv()[0])
            .map_err(|_| INVALID)?;
        let mut bytes = Vec::new();
        (&mut program)
            .take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|_| INVALID)?;
        let hash: String = digest(&SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if hash != HASH {
            return Err(INVALID.into());
        }
        let binding = a
            .bastion
            .as_ref()
            .filter(|b| b.is_windows_ssh())
            .ok_or(FAILED)?;
        let name = format!(r"\\.\pipe\opshub-{}", uuid::Uuid::new_v4());
        let pipe = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .max_instances(1)
            .create(&name)
            .map_err(|_| FAILED)?;
        // 固定资源与目标身份的逻辑主机名，不受回环端口变更影响。保留 Plink 指纹核验。
        let alias = format!("opshub-{}-{}", super::uuid(&a.id)?, binding.target_id);
        cmd.get_argv_mut().splice(
            1..1,
            ["-loghost", &alias, "-pwfile", &name].map(std::ffi::OsString::from),
        );
        Ok((
            cmd,
            Self {
                _program: program,
                pipe,
            },
        ))
    }

    pub(super) async fn send(mut self, pid: Option<u32>, a: &Asset) -> Result<()> {
        let pid = pid.ok_or(FAILED)?;
        tokio::time::timeout(Duration::from_secs(10), self.pipe.connect())
            .await
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)?;
        let mut client = 0;
        // SAFETY: 当前管道仍由 self 持有，client 是有效的可写 u32。
        let ok = unsafe { GetNamedPipeClientProcessId(self.pipe.as_raw_handle(), &mut client) };
        if ok == 0 || client != pid {
            return Err(FAILED.into());
        }
        let secret = crate::project_keys::get(&a.project, super::super::managed::STORE, &a.key_ref)
            .map_err(|_| "项目凭据不可用，请解锁项目或重新保存密码")?;
        self.write(Zeroizing::new(secret)).await
    }

    async fn write(&mut self, mut secret: Zeroizing<Vec<u8>>) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        if secret.is_empty() || secret.len() > 1024 || secret.iter().any(u8::is_ascii_control) {
            return Err("请重新保存有效的 SSH 密码".into());
        }
        secret.push(b'\n');
        self.pipe
            .write_all(&secret)
            .await
            .map_err(|_| FAILED.into())
    }
}
