//! 天玥回环连接。仅在 Xshell 元数据与本次转发、网关相符时提供跨会话身份。
use super::*;
use std::{
    io::Read,
    mem::{offset_of, size_of},
    net::Ipv4Addr,
    os::windows::fs::MetadataExt,
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_MODULE as Row, MIB_TCPTABLE_OWNER_MODULE as Table,
        MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_MODULE_ALL,
    },
    Networking::WinSock::AF_INET,
    System::{
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};
use zeroize::Zeroizing;

const LOCAL: u32 = u32::from_ne_bytes([127, 0, 0, 1]);

fn connections() -> Result<Vec<Row>> {
    let mut size = 0;
    for _ in 0..4 {
        if size > 32 * 1024 * 1024 {
            break;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer is aligned for Table and has at least size bytes.
        let ptr = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        match unsafe {
            GetExtendedTcpTable(
                ptr,
                &mut size,
                0,
                AF_INET.into(),
                TCP_TABLE_OWNER_MODULE_ALL,
                0,
            )
        } {
            ERROR_INSUFFICIENT_BUFFER => continue,
            ERROR_SUCCESS if !buf.is_empty() => {
                let start = offset_of!(Table, table);
                let count = buf[0] as u32 as usize;
                if count > (buf.len() * 8 - start) / size_of::<Row>() {
                    break;
                }
                // SAFETY: the checked row range is aligned and within the initialized buffer.
                let rows =
                    unsafe { std::slice::from_raw_parts(ptr.byte_add(start).cast::<Row>(), count) };
                return Ok(rows
                    .iter()
                    .filter(|r| {
                        r.liCreateTimestamp > 0
                            && ((r.dwLocalAddr == LOCAL
                                && r.dwState == MIB_TCP_STATE_LISTEN as u32)
                                || r.dwState == MIB_TCP_STATE_ESTAB as u32)
                    })
                    .copied()
                    .collect());
            }
            _ => break,
        }
    }
    Err("无法读取 Windows 本机会话，请刷新重试".into())
}

fn image(pid: u32) -> Option<PathBuf> {
    let (mut current, mut owner) = (0, 0);
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: both IDs and the path buffer are writable, and the handle is closed after the query.
    unsafe {
        if ProcessIdToSessionId(std::process::id(), &mut current) == 0
            || ProcessIdToSessionId(pid, &mut owner) == 0
            || current != owner
        {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
    }
    Some(String::from_utf16(path.get(..len as usize)?).ok()?.into())
}

struct Profile {
    target: Ipv4Addr,
    account: String,
    port: u16,
    modified: u64,
}

impl Profile {
    fn read(path: &Path) -> Option<Self> {
        let (account, host) = path
            .file_name()?
            .to_str()?
            .strip_suffix(").xsh")?
            .split_once("(SSH)@(")?;
        let target = host.parse::<Ipv4Addr>().ok()?;
        if !component(account) || target.is_loopback() || target.is_unspecified() {
            return None;
        }
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() > 65536 {
            return None;
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len() as usize));
        fs::File::open(path)
            .ok()?
            .take(65537)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() != meta.len() as usize
            || !bytes.starts_with(&[0xff, 0xfe])
            || bytes.len() % 2 != 0
        {
            return None;
        }
        // Xshell 文件可能包含其他凭据。临时缓冲区离开作用域时清零，只保留路由字段。
        let chars = Zeroizing::new(
            bytes[2..]
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        );
        let text = Zeroizing::new(String::from_utf16(&chars).ok()?);
        let mut section = "";
        let mut fields = std::collections::HashMap::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
            } else if let Some((k, v)) = line.split_once('=') {
                if matches!(
                    (section, k),
                    ("[CONNECTION]", "Host" | "Port" | "Protocol")
                        | ("[CONNECTION:AUTHENTICATION]", "UserName")
                ) && fields.insert(k, v).is_some()
                {
                    return None;
                }
            }
        }
        if *fields.get("Host")? != LOOPBACK
            || *fields.get("Protocol")? != "SSH"
            || *fields.get("UserName")? != account
        {
            return None;
        }
        Some(Self {
            target,
            account: account.into(),
            port: fields.get("Port")?.parse().ok()?,
            modified: meta.last_write_time(),
        })
    }
}

fn profiles() -> Vec<Profile> {
    let Some(root) = std::env::var_os("APPDATA") else {
        return vec![];
    };
    let Ok(dir) = fs::read_dir(PathBuf::from(root).join(r"NetSarang\Xshell\Sessions")) else {
        return vec![];
    };
    dir.flatten()
        .filter_map(|entry| Profile::read(&entry.path()))
        .collect()
}

fn enrich(s: &mut Session, listener: &Row, peer: &Row, rows: &[Row], profiles: &[Profile]) {
    const SECOND: u64 = 10_000_000; // Windows FILETIME
    let mut matches = profiles.iter().filter(|p| {
        p.port == s.local_port
            && p.modified.abs_diff(listener.liCreateTimestamp as u64) <= 30 * SECOND
            && p.modified.abs_diff(peer.liCreateTimestamp as u64) <= 30 * SECOND
    });
    let Some(p) = matches.next() else { return };
    if matches.next().is_some() {
        return;
    }
    // 一个天玥进程可以承载多个网关。只关联与此连接同时建立且网关唯一的外连。
    let gateways: HashSet<_> = rows
        .iter()
        .filter(|r| {
            r.dwOwningPid == listener.dwOwningPid
                && r.dwState == MIB_TCP_STATE_ESTAB as u32
                && r.dwLocalAddr != LOCAL
                && r.liCreateTimestamp.abs_diff(peer.liCreateTimestamp) <= 5 * SECOND
        })
        .map(|r| Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes()))
        .filter(|addr| !addr.is_loopback() && !addr.is_unspecified())
        .collect();
    if gateways.len() != 1 {
        return;
    }
    let b = &mut s.binding;
    b.gateway = gateways.iter().next().unwrap().to_string();
    b.asset = p.target.to_string();
    b.target_id = b.xshell_id(&p.account);
}

fn identify(
    rows: &[Row],
    profiles: &[Profile],
    tunnel: impl Fn(u32) -> bool,
    client: impl Fn(u32) -> Option<&'static str>,
) -> Vec<Session> {
    let mut result = vec![];
    for listener in rows
        .iter()
        .filter(|r| r.dwState == MIB_TCP_STATE_LISTEN as u32)
    {
        let pid = listener.dwOwningPid;
        let port = u16::from_be(listener.dwLocalPort as u16);
        if port == 0 || !tunnel(pid) {
            continue;
        }
        // 同端口追加登录不能让原绑定消失。始终按最早的客户端连接计算会话指纹。
        let hits = rows.iter().filter_map(|peer| {
            if peer.dwState != MIB_TCP_STATE_ESTAB as u32
                || peer.dwLocalAddr != LOCAL
                || peer.dwRemoteAddr != LOCAL
                || peer.dwRemotePort != listener.dwLocalPort
                || !rows.iter().any(|r| {
                    r.dwState == MIB_TCP_STATE_ESTAB as u32
                        && r.dwOwningPid == pid
                        && r.dwLocalAddr == LOCAL
                        && r.dwRemoteAddr == LOCAL
                        && r.dwLocalPort == peer.dwRemotePort
                        && r.dwRemotePort == peer.dwLocalPort
                })
            {
                return None;
            }
            let name = client(peer.dwOwningPid)?;
            let id = fingerprint(&[
                "tianyue-win",
                name,
                &pid.to_string(),
                &port.to_string(),
                &listener.liCreateTimestamp.to_string(),
                &peer.dwOwningPid.to_string(),
                &peer.dwLocalPort.to_string(),
                &peer.liCreateTimestamp.to_string(),
            ]);
            Some((
                peer,
                Session {
                    local_port: port,
                    binding: Binding {
                        source: "tianyue-win".into(),
                        gateway: "Bastion".into(),
                        asset: name.into(),
                        service: "SSH".into(),
                        service_port: 0,
                        target_id: id.clone(),
                        session: id,
                    },
                },
            ))
        });
        if let Some((peer, mut one)) =
            hits.min_by_key(|(p, _)| (p.liCreateTimestamp, p.dwLocalPort))
        {
            if one.binding.asset == "Xshell" {
                enrich(&mut one, listener, peer, rows, profiles);
            }
            result.push(one);
        }
    }
    result
}

pub(super) fn sessions() -> Result<Vec<Session>> {
    let rows = connections()?;
    let tunnel = |pid| {
        image(pid).is_some_and(|path| {
            ["ProgramFiles(x86)", "ProgramFiles"]
                .iter()
                .filter_map(std::env::var_os)
                .any(|root| {
                    PathBuf::from(root)
                        .join(r"Bastion\bh_am_pfe_tunnel.exe")
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.to_string_lossy())
                })
        })
    };
    let client = |pid| match image(pid)?
        .file_name()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "xshellcore.exe" | "xshell.exe" => Some("Xshell"),
        "putty.exe" => Some("PuTTY"),
        _ => None,
    };
    let sessions = identify(&rows, &profiles(), tunnel, client);
    if sessions.is_empty() {
        return Err(
            "未识别到天玥 SSH 会话，请从天玥启动 Xshell 或 PuTTY 并保持在线，再刷新。".into(),
        );
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xshell_profile_and_port_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("demo(SSH)@(192.0.2.21).xsh");
        let write = |s: &str| {
            let text = format!("\u{feff}[CONNECTION]\r\nHost=127.0.0.1\r\nProtocol=SSH\r\nPort=51111\r\n{s}[CONNECTION:AUTHENTICATION]\r\nUserName=demo\r\n");
            fs::write(
                &file,
                text.encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        };
        write("Port=51234\r\n");
        assert!(Profile::read(&file).is_none());
        write("");
        let p = Profile::read(&file).unwrap();
        assert_eq!(p.port, 51111);
        let stamp = p.modified;
        let scan = |port: u16, account: &str, gateway: u32, offset: u64| {
            let row = |state: i32, pid, local: u16, remote: u16| Row {
                dwState: state as u32,
                dwOwningPid: pid,
                dwLocalPort: local.to_be().into(),
                dwRemotePort: remote.to_be().into(),
                dwLocalAddr: LOCAL,
                dwRemoteAddr: LOCAL,
                liCreateTimestamp: stamp as i64,
                ..Row::default()
            };
            let mut wan = row(MIB_TCP_STATE_ESTAB, 1, 45001, 443);
            wan.dwLocalAddr = u32::from_ne_bytes([192, 0, 2, 10]);
            wan.dwRemoteAddr = gateway;
            let rows = [
                row(MIB_TCP_STATE_LISTEN, 1, port, 0),
                row(MIB_TCP_STATE_ESTAB, 1, port, 45555),
                row(MIB_TCP_STATE_ESTAB, 2, 45555, port),
                wan,
            ];
            let profile = Profile {
                port,
                account: account.into(),
                target: p.target,
                modified: stamp + offset,
            };
            identify(
                &rows,
                &[profile],
                |pid| pid == 1,
                |pid| (pid == 2).then_some("Xshell"),
            )
            .pop()
            .unwrap()
        };
        let gw = u32::from_ne_bytes([192, 0, 2, 1]);
        let first = scan(51111, "demo", gw, 0).binding;
        first.validate("ssh").unwrap();
        assert!(first.xshell_account("demo"));
        let next = scan(51112, "demo", gw, 0);
        assert_ne!(first.session, next.binding.session);
        let rows = std::slice::from_ref(&next);
        assert!(first.verify_copy_session(rows, "demo").is_err());
        assert!(next.binding.verify_copy_session(rows, "other").is_err());
        next.binding.verify_copy_session(rows, "demo").unwrap();
        assert_eq!(first.xshell_route(&[next]).unwrap().0, 51112);
        assert!(first.select(vec![scan(51112, "other", gw, 0)]).is_err());
        assert!(first.select(vec![scan(51112, "demo", gw + 1, 0)]).is_err());
        assert!(first
            .select(vec![scan(51112, "demo", gw, 310_000_000)])
            .is_err());
        assert!(first
            .select(vec![scan(51111, "demo", gw, 0), scan(51112, "demo", gw, 0)])
            .is_err());
        let legacy = scan(51111, "demo", gw, 310_000_000).binding;
        assert!(!legacy.xshell_target());
        let rows = [scan(51112, "demo", gw, 0)];
        assert!(
            legacy
                .xshell_upgrade(&rows, "Xshell-192.0.2.21", "demo")
                .unwrap()
                .unwrap()
                .1
        );
        assert!(legacy
            .xshell_upgrade(&rows, "Xshell-192.0.2.22", "demo")
            .unwrap()
            .is_none());
        assert!(legacy
            .xshell_upgrade(&rows, "Xshell-192.0.2.21", "other")
            .unwrap()
            .is_none());
    }
    #[test]
    #[ignore = "只验证本机 Xshell 天玥配置的读取，不连接"]
    fn local_xshell_profile() {
        let port: u16 = std::env::var("OPSHUB_PROFILE_PORT")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(profiles().iter().filter(|p| p.port == port).count(), 1);
    }
    #[test]
    fn only_live_pair_and_no_rebinding() {
        let row = |state: i32, pid, local: u16, remote: u16| Row {
            dwState: state as u32,
            dwOwningPid: pid,
            dwLocalPort: local.to_be().into(),
            dwRemotePort: remote.to_be().into(),
            dwLocalAddr: LOCAL,
            dwRemoteAddr: LOCAL,
            liCreateTimestamp: 10,
            ..Row::default()
        };
        let mut rows = vec![
            row(MIB_TCP_STATE_LISTEN, 1, 50001, 0),
            row(MIB_TCP_STATE_ESTAB, 1, 50001, 51000),
            row(MIB_TCP_STATE_ESTAB, 2, 51000, 50001),
        ];
        let scan =
            |r: &[Row]| identify(r, &[], |pid| pid == 1, |pid| (pid == 2).then_some("PuTTY"));
        let binding = scan(&rows).pop().unwrap().binding;
        assert!(binding.validate("ssh").is_ok());
        assert!(binding.validate("oracle").is_err());
        assert_eq!(binding.select(scan(&rows)).unwrap(), 50001);
        assert!(scan(&rows[..2]).is_empty());
        let mut extra = row(MIB_TCP_STATE_ESTAB, 2, 51001, 50001);
        extra.liCreateTimestamp += 2;
        let mut both = vec![extra, row(MIB_TCP_STATE_ESTAB, 1, 50001, 51001)];
        both.extend_from_slice(&rows);
        assert_eq!(binding.select(scan(&both)).unwrap(), 50001);
        both.pop();
        assert!(binding.select(scan(&both)).is_err());
        rows[2].liCreateTimestamp += 1;
        assert!(binding.select(scan(&rows)).is_err());
        rows[2].dwOwningPid = 3;
        assert!(scan(&rows).is_empty());
    }
    #[tokio::test]
    #[ignore = "只读取已打开的天玥回环会话，不发起连接"]
    async fn live_ssh() {
        for s in bastion_sessions("tianyue-win".into(), "ssh".into())
            .await
            .unwrap()
        {
            assert_eq!(s.binding.resolve("ssh").await.unwrap(), s.local_port);
            println!("verified {} {}", s.binding.asset, s.local_port);
        }
    }
}
