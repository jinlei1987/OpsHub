//! 导入主机文件时按内容识别格式：zip（Xshell 会话包或 .xts）、单个 .xsh，或交由前端解析的 OpenSSH 配置。
//! Xshell 会话只取名称、主机、端口和用户。密码行不解析、不返回；文件由前端以字节上传，不传路径。
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use tauri::ipc::{InvokeBody, Request};
use zip::read::ZipFile;

type Result<T> = std::result::Result<T, String>;

const INPUT: usize = 32 * 1024 * 1024;
const ENTRY: usize = 256 * 1024;
const TOTAL: usize = 16 * 1024 * 1024;
const ENTRIES: usize = 1000;
const SESSIONS: usize = 500;

#[derive(Debug, PartialEq)]
struct Session {
    name: String,
    host: String,
    port: u16,
    user: String,
}
#[derive(Debug, PartialEq)]
enum Parsed {
    // OpenSSH 配置由前端按原有规则解析。
    Config,
    Xshell(Vec<Session>),
}
// 跳过项按原因计数，界面据此提示需要手动处理多少台。
#[derive(Default)]
struct Skipped(BTreeMap<&'static str, usize>);
impl Skipped {
    fn add(&mut self, why: &'static str) {
        *self.0.entry(why).or_default() += 1;
    }
}

fn decode(raw: &[u8]) -> Option<String> {
    // Xshell 自 6 起以带 BOM 的 UTF-16 保存会话，更早的版本是本地编码，按 UTF-8 有损读取。
    let utf16 = |rest: &[u8], big: bool| {
        let (pairs, tail) = rest.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        let units: Vec<u16> = pairs
            .iter()
            .map(|c| {
                if big {
                    u16::from_be_bytes(*c)
                } else {
                    u16::from_le_bytes(*c)
                }
            })
            .collect();
        String::from_utf16(&units).ok()
    };
    match raw {
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        [0xef, 0xbb, 0xbf, rest @ ..] => Some(String::from_utf8_lossy(rest).into_owned()),
        _ => Some(String::from_utf8_lossy(raw).into_owned()),
    }
}
// 只读取指定段内的指定键，其余行（含密码）不解析。
fn field<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            inside = line[1..line.len() - 1].eq_ignore_ascii_case(section);
        } else if inside {
            if let Some((name, value)) = line.split_once('=') {
                if name.trim().eq_ignore_ascii_case(key) {
                    return Some(value.trim());
                }
            }
        }
    }
    None
}
// 与资源保存时的主机、用户名和名称规则一致。
fn part(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() <= 253
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= 64
        && !s.chars().any(char::is_control)
}

fn session(name: &str, raw: &[u8], skipped: &mut Skipped) -> Option<Session> {
    let Some(text) = decode(raw) else {
        skipped.add("文件损坏");
        return None;
    };
    if field(&text, "CONNECTION", "PROTOCOL").is_some_and(|p| !p.eq_ignore_ascii_case("SSH")) {
        skipped.add("非 SSH 会话");
        return None;
    }
    if field(&text, "CONNECTION:PROXY", "PROXY").is_some_and(|p| !p.is_empty()) {
        skipped.add("经代理或跳板连接");
        return None;
    }
    let host = field(&text, "CONNECTION", "HOST").unwrap_or_default();
    let user = field(&text, "CONNECTION:AUTHENTICATION", "USERNAME").unwrap_or_default();
    if user.is_empty() {
        skipped.add("缺少用户名");
        return None;
    }
    let port = match field(&text, "CONNECTION", "PORT") {
        None | Some("") => 22,
        Some(p) => match p.parse::<u16>() {
            Ok(n) if n >= 1 => n,
            _ => {
                skipped.add("端口无效");
                return None;
            }
        },
    };
    if !part(host) || !part(user) {
        skipped.add("主机或用户名无效");
        return None;
    }
    if !valid_name(name) {
        skipped.add("名称无效");
        return None;
    }
    Some(Session {
        name: name.to_owned(),
        host: host.to_owned(),
        port,
        user: user.to_owned(),
    })
}

// 资源管理器以本地编码写入文件名且不设 UTF-8 标志，但附带 Info-ZIP Unicode Path 字段。
fn entry_name<R: Read>(file: &ZipFile<'_, R>) -> Option<String> {
    for field in file.extra_data_fields() {
        if let zip::ExtraField::UnicodePath(u) = field {
            if let Ok(name) = u.clone().unwrap_valid(file.name_raw()) {
                if let Ok(name) = String::from_utf8(name.to_vec()) {
                    return Some(name);
                }
            }
        }
    }
    std::str::from_utf8(file.name_raw()).ok().map(str::to_owned)
}

fn archive(bytes: &[u8], skipped: &mut Skipped) -> Result<Vec<Session>> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "无法读取压缩包，请使用 zip 格式")?;
    if zip.len() > ENTRIES {
        return Err("压缩包内文件过多，请按文件夹分批打包".into());
    }
    let (mut sessions, mut total, mut found) = (Vec::new(), 0usize, false);
    for i in 0..zip.len() {
        // by_index 会在返回加密条目前报错，先读目录元数据，避免单个条目中止整批导入。
        let file = zip
            .by_index_data(i)
            .map_err(|_| "压缩包已损坏或使用了不支持的压缩方式")?;
        if file.is_dir() {
            continue;
        }
        let raw = file.name_raw();
        let base = raw.rsplit(|b| *b == b'/').next().unwrap_or(raw);
        if !base.to_ascii_lowercase().ends_with(b".xsh") || base.starts_with(b"._") {
            continue;
        }
        found = true;
        if file.encrypted() {
            skipped.add("文件已加密");
            continue;
        }
        let file = zip
            .by_index(i)
            .map_err(|_| "压缩包已损坏或使用了不支持的压缩方式")?;
        let Some(path) = entry_name(&file) else {
            skipped.add("文件名编码无法识别");
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or(&path);
        // Unicode Path 可与原始条目名称不同，必须独立校验后缀与 UTF-8 边界。
        let Some(stem) = name
            .get(..name.len().saturating_sub(4))
            .filter(|stem| name[stem.len()..].eq_ignore_ascii_case(".xsh"))
        else {
            skipped.add("名称无效");
            continue;
        };
        let mut data = Vec::new();
        file.take(ENTRY as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| "压缩包已损坏")?;
        if data.len() > ENTRY {
            skipped.add("文件过大");
            continue;
        }
        total += data.len();
        if total > TOTAL {
            return Err("压缩包解压后超过 16 MiB，请按文件夹分批打包".into());
        }
        if let Some(s) = session(stem, &data, skipped) {
            sessions.push(s);
        }
        if sessions.len() > SESSIONS {
            return Err("一次最多导入 500 个会话，请按文件夹分批打包".into());
        }
    }
    if !found {
        return Err("压缩包内没有 Xshell 会话（.xsh）".into());
    }
    Ok(sessions)
}

// 按内容识别：zip 魔数、UTF-16 BOM 或 .xsh 扩展名视为 Xshell 会话，其余交给前端按 OpenSSH 配置解析。
fn import(bytes: &[u8], name: &str, skipped: &mut Skipped) -> Result<Parsed> {
    if bytes.starts_with(b"PK\x03\x04") {
        return Ok(Parsed::Xshell(archive(bytes, skipped)?));
    }
    let lower = name.to_ascii_lowercase();
    if matches!(bytes, [0xff, 0xfe, ..] | [0xfe, 0xff, ..]) || lower.ends_with(".xsh") {
        // 单个会话的名称取上传时的文件名。
        let stem = if lower.ends_with(".xsh") {
            &name[..name.len() - 4]
        } else {
            name
        };
        return Ok(Parsed::Xshell(
            session(stem, bytes, skipped).into_iter().collect(),
        ));
    }
    Ok(Parsed::Config)
}

// 文件名经请求头传入时做了百分号编码，请求头只允许 ASCII。
fn percent_decode(s: &str) -> String {
    let hex = |v: u8| (v as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(high), Some(low)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
pub fn ssh_hosts_import(request: Request<'_>) -> Result<Value> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("请上传要导入的文件".into());
    };
    if bytes.len() > INPUT {
        return Err("请选择 32 MiB 内的文件".into());
    }
    let name = request
        .headers()
        .get("x-name")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .unwrap_or_default();
    let mut skipped = Skipped::default();
    Ok(match import(bytes, &name, &mut skipped)? {
        Parsed::Config => json!({"format": "config"}),
        Parsed::Xshell(sessions) => json!({
            "format": "xshell",
            "items": sessions
                .iter()
                .map(|s| json!({"name": s.name, "host": s.host, "port": s.port, "user": s.user}))
                .collect::<Vec<_>>(),
            "skipped": skipped.0,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    const INI: &str =
        "[CONNECTION:PROXY]\nProxy=\n[CONNECTION]\nHost=10.19.10.1\nPort=22022\nProtocol=SSH\n\
         [CONNECTION:AUTHENTICATION]\nPassword=not-read\nUserName=root\n";
    fn xsh(text: &str) -> Vec<u8> {
        let mut raw = vec![0xff, 0xfe];
        raw.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        raw
    }
    fn row(name: &str, raw: &[u8]) -> (Option<Session>, Vec<(&'static str, usize)>) {
        let mut skipped = Skipped::default();
        let session = session(name, raw, &mut skipped);
        (session, skipped.0.into_iter().collect())
    }
    fn list(bytes: &[u8], name: &str, skipped: &mut Skipped) -> Vec<Session> {
        match import(bytes, name, skipped).unwrap() {
            Parsed::Xshell(sessions) => sessions,
            Parsed::Config => panic!("应识别为 Xshell 会话"),
        }
    }

    #[test]
    fn reads_utf16_sessions_and_skips_incomplete_ones() {
        let (ok, none) = row("10.19.10.1_域名转发", &xsh(INI));
        assert_eq!(none, vec![]);
        assert_eq!(
            ok,
            Some(Session {
                name: "10.19.10.1_域名转发".into(),
                host: "10.19.10.1".into(),
                port: 22022,
                user: "root".into()
            })
        );
        // 大端 BOM、UTF-8、缺少端口时取 22。
        let mut be = vec![0xfe, 0xff];
        be.extend(
            INI.replace("Port=22022\n", "")
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        );
        assert_eq!(row("a", &be).0.unwrap().port, 22);
        assert_eq!(
            row("b", INI.replace("\n", "\r\n").as_bytes())
                .0
                .unwrap()
                .port,
            22022
        );
        for (text, name, why) in [
            (
                INI.replace("Protocol=SSH", "Protocol=TELNET"),
                "a",
                "非 SSH 会话",
            ),
            (
                INI.replace("Proxy=\n", "Proxy=office\n"),
                "a",
                "经代理或跳板连接",
            ),
            (INI.replace("UserName=root", "UserName="), "a", "缺少用户名"),
            (INI.replace("Port=22022", "Port=70000"), "a", "端口无效"),
            (INI.replace("Port=22022", "Port=0"), "a", "端口无效"),
            (
                INI.replace("Host=10.19.10.1", "Host=-x"),
                "a",
                "主机或用户名无效",
            ),
            (INI.to_owned(), " leading", "名称无效"),
            (INI.to_owned(), &"长".repeat(65), "名称无效"),
        ] {
            let (session, skipped) = row(name, &xsh(&text));
            assert!(session.is_none(), "{why}");
            assert_eq!(skipped, vec![(why, 1)], "{why}");
        }
        assert_eq!(row("a", &[0xff, 0xfe, 1]).1, vec![("文件损坏", 1)]);
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(0xFFFF_FFFFu32, |crc, &b| {
            (0..8).fold(crc ^ b as u32, |c, _| {
                if c & 1 == 1 {
                    c >> 1 ^ 0xEDB8_8320
                } else {
                    c >> 1
                }
            })
        })
    }
    // 模拟资源管理器打包：文件名为本地编码且不设 UTF-8 标志，附带 Info-ZIP Unicode Path 字段。
    fn explorer_zip(name_gbk: &[u8], unicode_name: Option<&[u8]>, data: &[u8]) -> Vec<u8> {
        let mut extra = vec![];
        if let Some(unicode_name) = unicode_name {
            // 字段头（标识 0x7075、长度）+ 版本 1 + 文件名 CRC-32 + UTF-8 名称。
            let body = [
                vec![1u8],
                crc32(name_gbk).to_le_bytes().to_vec(),
                unicode_name.to_vec(),
            ]
            .concat();
            extra = [
                vec![0x75, 0x70],
                (body.len() as u16).to_le_bytes().to_vec(),
                body,
            ]
            .concat();
        }
        let mut out = b"PK\x03\x04".to_vec();
        out.extend([20u16, 0, 0].map(|v| v.to_le_bytes()).concat());
        out.extend(0u32.to_le_bytes());
        out.extend(crc32(data).to_le_bytes());
        out.extend([(data.len() as u32); 2].map(|v| v.to_le_bytes()).concat());
        out.extend(
            [name_gbk.len() as u16, extra.len() as u16]
                .map(|v| v.to_le_bytes())
                .concat(),
        );
        out.extend(name_gbk);
        out.extend(&extra);
        out.extend(data);
        let start = out.len();
        out.extend(b"PK\x01\x02");
        out.extend([0x003fu16, 20, 0, 0].map(|v| v.to_le_bytes()).concat());
        out.extend(0u32.to_le_bytes());
        out.extend(crc32(data).to_le_bytes());
        out.extend([(data.len() as u32); 2].map(|v| v.to_le_bytes()).concat());
        out.extend(
            [name_gbk.len() as u16, extra.len() as u16, 0, 0, 0]
                .map(|v| v.to_le_bytes())
                .concat(),
        );
        out.extend(0u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(name_gbk);
        out.extend(&extra);
        let size = out.len() - start;
        out.extend(b"PK\x05\x06");
        out.extend(0u32.to_le_bytes());
        out.extend([1u16, 1].map(|v| v.to_le_bytes()).concat());
        out.extend((size as u32).to_le_bytes());
        out.extend((start as u32).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    #[test]
    fn restores_explorer_entry_names_from_the_unicode_path_field() {
        // “域名转发” 的 GBK 编码；没有该字段时不能猜测编码。
        let zip = explorer_zip(
            b"10.19.10.1_\xd3\xf2\xc3\xfb\xd7\xaa\xb7\xa2.xsh",
            Some("10.19.10.1_域名转发.xsh".as_bytes()),
            &xsh(INI),
        );
        let mut skipped = Skipped::default();
        let sessions = list(&zip, "", &mut skipped);
        assert_eq!(skipped.0.len(), 0);
        assert_eq!(sessions[0].name, "10.19.10.1_域名转发");
        // 既无 UTF-8 标志也无扩展字段时不能猜测编码。
        let zip = explorer_zip(b"\xd3\xf2\xc3\xfb.xsh", None, &xsh(INI));
        let mut skipped = Skipped::default();
        assert!(list(&zip, "", &mut skipped).is_empty());
        assert_eq!(
            skipped.0.into_iter().collect::<Vec<_>>(),
            vec![("文件名编码无法识别", 1)]
        );
        assert_eq!(percent_decode("%E5%9F%9F%E5%90%8D_1.xsh%25"), "域名_1.xsh%");
        assert_eq!(percent_decode("bad%zz"), "bad%zz");
    }

    fn written_zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            if name.ends_with('/') {
                writer.add_directory(name.to_owned(), options).unwrap();
            } else {
                writer.start_file(name.to_owned(), options).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn mixed_archive_keeps_readable_sessions() {
        let mut bytes = written_zip(&[("open.xsh", xsh(INI)), ("locked.xsh", xsh(INI))]);
        // 目录和本地头都声明第二个条目加密，导入器不应打开其数据流。
        for (magic, offset) in [(&b"PK\x03\x04"[..], 6), (&b"PK\x01\x02"[..], 8)] {
            let pos = bytes.windows(4).rposition(|b| b == magic).unwrap();
            bytes[pos + offset] |= 1;
        }
        let mut skipped = Skipped::default();
        let rows = archive(&bytes, &mut skipped).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "open");
        assert_eq!(skipped.0.get("文件已加密"), Some(&1));
    }

    #[test]
    fn archive_ignores_other_files_and_counts_skipped_ones() {
        let zip = written_zip(&[
            ("中吴/", vec![]),
            ("folder.ini", b"[Folder]".to_vec()),
            ("中吴/a.xsh", xsh(INI)),
            (
                "中吴/sub/B.XSH",
                xsh(&INI.replace("Host=10.19.10.1", "Host=10.19.10.2")),
            ),
            ("中吴/._c.xsh", b"junk".to_vec()),
            (
                "中吴/telnet.xsh",
                xsh(&INI.replace("Protocol=SSH", "Protocol=TELNET")),
            ),
            ("中吴/broken.xsh", vec![0xff, 0xfe, 1]),
            ("中吴/big.xsh", vec![0; ENTRY + 1]),
        ]);
        let mut skipped = Skipped::default();
        let sessions = list(&zip, "", &mut skipped);
        assert_eq!(
            sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["a", "B"]
        );
        assert_eq!(sessions[1].host, "10.19.10.2");
        let mut reasons: Vec<_> = skipped.0.into_iter().collect();
        reasons.sort();
        assert_eq!(
            reasons,
            vec![("文件损坏", 1), ("文件过大", 1), ("非 SSH 会话", 1)]
        );
    }

    #[test]
    fn detects_archives_sessions_and_configs_by_content() {
        let mut skipped = Skipped::default();
        // 单个会话按上传的文件名命名；带 BOM 时即使没有扩展名也按会话读取。
        assert_eq!(list(&xsh(INI), "域名.xsh", &mut skipped)[0].name, "域名");
        assert_eq!(list(&xsh(INI), "config", &mut skipped)[0].name, "config");
        assert_eq!(
            list(INI.as_bytes(), "old.XSH", &mut skipped)[0].host,
            "10.19.10.1"
        );
        // 其余内容交给前端按 OpenSSH 配置解析，包括无法识别的文本。
        for (bytes, name) in [
            (&b"Host app\n HostName demo.invalid\n"[..], "config"),
            (b"", ""),
            ("中文".as_bytes(), "notes.txt"),
        ] {
            assert_eq!(
                import(bytes, name, &mut skipped).unwrap(),
                Parsed::Config,
                "{name}"
            );
        }
        // 损坏的 zip 和不含会话的 zip 直接报错。
        assert!(import(b"PK\x03\x04broken", "x.zip", &mut skipped).is_err());
        let zip = written_zip(&[("a.txt", b"x".to_vec())]);
        assert!(import(&zip, "a.zip", &mut skipped)
            .unwrap_err()
            .contains("没有 Xshell 会话"));
    }

    #[test]
    #[ignore = "需要本机 Xshell 会话压缩包，路径由 XSH_ZIP 指定"]
    fn xshell_real() {
        let path = std::env::var("XSH_ZIP").expect("XSH_ZIP");
        let bytes = std::fs::read(&path).unwrap();
        let mut skipped = Skipped::default();
        let sessions = list(&bytes, "", &mut skipped);
        assert!(sessions.len() > 1, "{path}");
        println!("{} sessions, skipped {:?}", sessions.len(), skipped.0);
    }
}
