use super::{
    engine::{Engine, Output},
    Result,
};
use serde_json::{json, Value};
// 只请求展示所需的字段，环境变量、标签、启动参数和网络驱动选项均不离开 Docker CLI。
const DETAILS: &str = concat!(
    r#"{"driver":{{json .HostConfig.LogConfig.Type}},"maxSize":{{json (index .HostConfig.LogConfig.Config "max-size")}},"#,
    r#""maxFile":{{json (index .HostConfig.LogConfig.Config "max-file")}},"logPath":{{json .LogPath}},"#,
    r#""ports":{{json .NetworkSettings.Ports}},"bindings":{{json .HostConfig.PortBindings}},"#,
    r#""mounts":[{{range $i,$m := .Mounts}}{{if $i}},{{end}}"#,
    r#"{"kind":{{json $m.Type}},"source":{{json $m.Source}},"target":{{json $m.Destination}},"writable":{{json $m.RW}}}{{end}}],"#,
    r#""networks":[{{$sep := ""}}{{range $name,$n := .NetworkSettings.Networks}}{{if $n}}{{$sep}}{{$sep = ","}}"#,
    r#"{"name":{{json $name}},"ipv4":{{json $n.IPAddress}},"ipv6":{{json $n.GlobalIPv6Address}},"gateway":{{json $n.Gateway}}}{{end}}{{end}}]}"#
);

#[derive(serde::Deserialize)]
struct Binding {
    #[serde(rename = "HostIp")]
    host: String,
    #[serde(rename = "HostPort")]
    port: String,
}
type Ports = std::collections::BTreeMap<String, Option<Vec<Binding>>>;

#[derive(serde::Deserialize, serde::Serialize)]
struct Mount {
    kind: String,
    source: String,
    target: String,
    writable: bool,
}
#[derive(serde::Deserialize, serde::Serialize)]
struct Network {
    name: String,
    ipv4: String,
    ipv6: String,
    gateway: String,
}
#[derive(serde::Deserialize)]
struct Details {
    #[serde(default)]
    driver: Option<String>,
    #[serde(rename = "maxSize")]
    max_size: Option<String>,
    #[serde(rename = "maxFile")]
    max_file: Option<String>,
    ports: Option<Ports>,
    bindings: Option<Ports>,
    mounts: Vec<Mount>,
    networks: Vec<Network>,
}

pub(super) fn details(text: &str) -> Result<Value> {
    let data: Details =
        serde_json::from_str(text).map_err(|_| "容器详情格式无效，请检查 Docker 版本")?;
    let mut ports = Vec::new();
    let mut active = data.ports.unwrap_or_default();
    // 停止的容器可能只有配置，不能将配置端口当作正在监听的端口。
    for (key, bindings) in data.bindings.unwrap_or_default() {
        if active
            .get(&key)
            .and_then(Option::as_ref)
            .is_some_and(|list| !list.is_empty())
        {
            continue;
        }
        let bindings = bindings.unwrap_or_default();
        if !bindings.is_empty() {
            active.remove(&key);
            for b in bindings {
                ports.push(json!({"target":key,"host":b.host,"port":b.port,"mode":"configured"}));
            }
        }
    }
    for (key, bindings) in active {
        let bindings = bindings.unwrap_or_default();
        if bindings.is_empty() {
            ports.push(json!({"target":key,"mode":"exposed"}));
        }
        for b in bindings {
            ports.push(json!({"target":key,"host":b.host,"port":b.port,"mode":"published"}));
        }
    }
    Ok(
        json!({"ports":ports,"mounts":data.mounts,"networks":data.networks,
        "driver":data.driver,"maxSize":data.max_size,"maxFile":data.max_file}),
    )
}

pub struct Operation<'a> {
    args: Vec<&'a str>,
    pub change: Option<&'static str>,
    action: &'a str,
}
impl<'a> Operation<'a> {
    pub(super) fn range(&mut self, start: &'a str, end: &'a str) -> Result<()> {
        let valid = |v: &str| {
            matches!(v.len(), 24 | 30)
                && v.ends_with('Z')
                && v.bytes()
                    .zip(if v.len() == 24 {
                        &b"0000-00-00T00:00:00.000Z"[..]
                    } else {
                        &b"0000-00-00T00:00:00.000000000Z"[..]
                    })
                    .all(|(a, b)| {
                        if *b == b'0' {
                            a.is_ascii_digit()
                        } else {
                            a == *b
                        }
                    })
        };
        // 请求区间为毫秒，翻页游标为纳秒。同一毫秒内须补齐精度再比较。
        let stamp = |v: &str| format!("{:0<29}", v.trim_end_matches('Z'));
        if self.action != "logs" || !valid(start) || !valid(end) || stamp(start) >= stamp(end) {
            return Err("请选择正确的日志起止时间".into());
        }
        self.args
            .splice(2..4, ["--since", start, "--until", end, "--tail", "2000"]);
        Ok(())
    }
    pub(super) fn since(&mut self, s: &'a str) -> Result<()> {
        if !(20..=40).contains(&s.len())
            || !s.ends_with('Z')
            || !s
                .bytes()
                .all(|c| c.is_ascii_digit() || b"-T:.Z".contains(&c))
        {
            return Err("日志游标无效".into());
        }
        self.args.splice(2..4, ["--since", s, "--tail", "2000"]);
        Ok(())
    }
}
pub fn operation<'a>(action: &'a str, id: &'a str) -> Result<Operation<'a>> {
    if action != "list" && (id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("需要完整容器 ID".into());
    }
    // 参数列表仅含常量和校验过的容器 ID，禁止透传任意 Docker 或远程 shell 命令。
    let (args, change) = match action {
        "list" => (
            vec![
                "ps",
                "-a",
                "--no-trunc",
                "--format",
                r#"{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Label "com.docker.compose.project"}}\t{{.Label "io.opshub.reference"}}"#,
            ],
            None,
        ),
        "details" => (vec!["container", "inspect", "--format", DETAILS, id], None),
        "stats" => (
            vec!["stats", "--no-stream", "--format", "{{json .}}", id],
            None,
        ),
        "logs" => (vec!["logs", "--timestamps", "--tail", "200", id], None),
        "start" => (vec!["start", id], Some("启动")),
        "stop" => (vec!["stop", id], Some("停止")),
        "restart" => (vec!["restart", id], Some("重启")),
        _ => return Err("不支持此容器操作".into()),
    };
    Ok(Operation {
        args,
        change,
        action,
    })
}
fn listing(text: &str) -> Result<Value> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let cols: Vec<_> = line.split('\t').collect();
        if cols.len() < 5 || cols[0].len() != 64 || !cols[0].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Docker 容器列表格式无效".into());
        }
        // 经 OpsHub 重建的容器按不可变 ID 启动，检查更新时仍须向用户展示原标签。
        let reference = cols.get(6).filter(|s| {
            !s.is_empty()
                && s.len() <= 300
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"./:_-@".contains(&c))
        });
        rows.push(
            json!({"id":cols[0],"name":cols[1],"image":cols[2],"state":cols[3],
            "status":cols[4],"compose":cols.get(5).unwrap_or(&""),"reference":reference}),
        );
    }
    Ok(json!({"containers":rows}))
}
pub async fn execute(engine: &Engine, op: &Operation<'_>) -> Result<Value> {
    let Output {
        out: stdout,
        err: stderr,
    } = engine.run(&op.args, &[]).await?;
    let text = String::from_utf8_lossy(&stdout);
    match op.action {
        "list" => listing(&text),
        "details" => {
            let mut data = details(&text)?;
            let raw: Value = serde_json::from_str(&text).map_err(|_| "容器详情无效")?;
            if let Some(path) = raw["logPath"].as_str() {
                let id = op.args.last().ok_or("无容器 ID")?;
                if path == format!("/var/lib/docker/containers/{id}/{id}-json.log")
                    || path == format!("/var/lib/docker/containers/{id}/local-logs/container.log")
                {
                    data["logBytes"] = json!(engine.log_size(path).await);
                }
            }
            Ok(data)
        }
        "logs" => {
            let err = String::from_utf8_lossy(&stderr);
            let mut lines: Vec<_> = text.lines().chain(err.lines()).collect();
            lines.sort_by_key(|line| line.split_whitespace().next().unwrap_or(""));
            Ok(json!({"logs":lines.join("\n")}))
        }
        "stats" => serde_json::from_str(&text).map_err(|_| "无法读取资源用量".into()),
        _ => Ok(json!({"ok":true})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_range_uses_full_precision() {
        let id = "a".repeat(64);
        let start = "2026-01-01T12:00:00.123Z";
        let end = "2026-01-01T12:00:00.123000001Z";
        let mut logs = operation("logs", &id).unwrap();
        assert!(logs.range(end, start).is_err());
        assert!(logs.range(start, "2026-01-01T12:00:00.123000000Z").is_err());
        logs.range(start, end).unwrap();
        assert_eq!(logs.args[5], end);
    }

    #[test]
    fn compose_rows() {
        let id = "c".repeat(64);
        let data = listing(&format!(
            "{id}\tweb\tapp:v1\trunning\tUp\tshop\n{id}\tcache\tredis\texited\tExit\t"
        ))
        .unwrap();
        assert_eq!(data["containers"][0]["compose"], "shop");
        assert_eq!(data["containers"][1]["compose"], "");
        assert!(listing("broken").is_err());
    }

    #[test]
    fn details_require_full_id_and_only_read_selected_fields() {
        assert!(operation("details", "abc").is_err());
        assert!(operation("details", &"z".repeat(64)).is_err());
        let id = "a".repeat(64);
        let op = operation("details", &id).unwrap();
        assert!(op.change.is_none());
        assert_eq!(op.args, ["container", "inspect", "--format", DETAILS, &id]);
        assert!(!DETAILS.contains('\'') && !DETAILS.contains(".Env"));
        assert!(details("bad data").is_err());
        let empty = details(r#"{"ports":null,"bindings":null,"mounts":[],"networks":[]}"#).unwrap();
        assert_eq!(empty["ports"], json!([]));
    }

    #[test]
    fn log_details_omit_paths_and_private_options() {
        let v=details(r#"{"driver":"json-file","maxSize":"10m","maxFile":"3","logPath":"/private/example","token":"private","ports":null,"mounts":[],"networks":[]}"#).unwrap();
        assert_eq!(v["driver"], "json-file");
        assert_eq!(v["maxFile"], "3");
        assert_eq!(v["maxSize"], "10m");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn separate_published_configured_and_unpublished_ports() {
        let info = details(r#"{
            "ports":{"80/tcp":[{"HostIp":"::","HostPort":"8080"},{"HostIp":"0.0.0.0","HostPort":"8080"}],"53/udp":null},
            "bindings":{"80/tcp":[{"HostIp":"","HostPort":"8080"}],"81/tcp":[{"HostIp":"","HostPort":""}]},
            "mounts":[{"kind":"bind","source":"/demo","target":"/app","writable":false}],
            "networks":[{"name":"demo","ipv4":"","ipv6":"::1","gateway":"","driver":"private-option"}]
        }"#).unwrap();
        assert_eq!(info["ports"].as_array().unwrap().len(), 4);
        assert_eq!(info["ports"][0]["mode"], "configured");
        assert_eq!(info["ports"][1]["mode"], "exposed");
        assert_eq!(info["ports"][2]["host"], "::");
        assert_eq!(info["mounts"][0]["writable"], false);
        assert!(!info.to_string().contains("private-option"));
    }
}
