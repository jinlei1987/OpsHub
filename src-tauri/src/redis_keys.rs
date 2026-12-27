use crate::{model::Profile, privacy::safe_text, recycle::check_target};
use redis::aio::MultiplexedConnection;
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, String>;
const BAD: &str = "请检查键名、类型和过期秒数，禁止同名覆盖或敏感内容";
// 比较源键内容和绝对过期时间，复制和改名均拒绝覆盖。不向前端传送源值。
const SCRIPT: &str = r#"
local op,mode,rev,ttl,kind,member,value=unpack(ARGV)
local src,dest=KEYS[1],KEYS[2]
local current=''
local expires=-1
if op~='redis_expire' and redis.call('EXISTS',dest)~=0 then return {'exists'} end
if op~='redis_create' then
 kind=redis.call('TYPE',src).ok
 if kind=='none' then return {'missing'} end
 if (redis.call('MEMORY','USAGE',src) or 1048577)>1048576 then return {'large'} end
 expires=redis.call('PEXPIRETIME',src)
 current=redis.sha1hex(redis.call('DUMP',src)..':'..expires)
end
if mode=='plan' then return {'ok',current,kind,tostring(expires)} end
if current~=rev then return {'changed'} end
local n=0
if op=='redis_create' then
 if kind=='string' then redis.call('SET',dest,value,'EX',ttl,'NX'); n=1
 else
 -- 先核对设置 TTL 的权限，避免写入永不过期的集合。
 if not redis.acl_check_cmd('EXPIRE',dest,ttl) then return {'acl'} end
 if kind=='hash' then redis.call('HSET',dest,member,value)
 elseif kind=='list' then redis.call('RPUSH',dest,value)
 elseif kind=='set' then redis.call('SADD',dest,value)
 elseif kind=='zset' then redis.call('ZADD',dest,member,value)
 else return {'invalid'} end
 n=redis.call('EXPIRE',dest,ttl)
 end
elseif op=='redis_copy' then n=redis.call('COPY',src,dest)
elseif op=='redis_rename' then n=redis.call('RENAMENX',src,dest)
elseif op=='redis_expire' then n=redis.call('EXPIRE',src,ttl) end
if n~=1 then return {'changed'} end
return {'ok'}
"#;
fn s<'a>(o: &'a Value, k: &str) -> &'a str {
    o[k].as_str().unwrap_or_default()
}
pub fn describe(p: &Profile, action: &str, o: &Value) -> Result<String> {
    let src = s(o, "source");
    let dst = s(o, "destination");
    let ttl = o["ttl"].as_u64().filter(|n| (1..=2147483647).contains(n));
    if !safe_text(src) || !safe_text(dst) {
        return Err(BAD.into());
    }
    if action != "redis_create" {
        check_target(p, src)?;
    }
    if action != "redis_expire" {
        check_target(p, dst)?;
    }
    Ok(match action {
        "redis_create" => {
            let kind = s(o, "kind");
            let member = s(o, "member");
            if !matches!(kind, "string" | "set" | "hash" | "zset" | "list")
                || !o["value"].is_string()
                || !safe_text(s(o, "value"))
                || !safe_text(member)
                || (kind == "hash" && member.is_empty())
                || (kind == "zset" && !member.parse::<f64>().is_ok_and(|v| v.is_finite()))
            {
                return Err(BAD.into());
            }
            format!("新建 {kind} 键 {dst} · {} 秒后过期", ttl.ok_or(BAD)?)
        }
        "redis_copy" if src != dst => format!("复制 {src} → {dst} · 沿用原到期时间"),
        "redis_rename" if src != dst => format!("重命名 {src} → {dst} · 原键名将不可用"),
        "redis_expire" => format!("键 {src} 将在 {} 秒后过期，过期后不可恢复", ttl.ok_or(BAD)?),
        _ => return Err(BAD.into()),
    })
}
pub async fn run(
    conn: &mut MultiplexedConnection,
    action: &str,
    o: &Value,
    preview: bool,
) -> Result<Value> {
    let source = s(o, "source");
    let dest = s(o, "destination");
    let result: Vec<String> = redis::cmd("EVAL")
        .arg(SCRIPT)
        .arg(2)
        .arg(if action == "redis_create" {
            dest
        } else {
            source
        })
        .arg(if action == "redis_expire" {
            source
        } else {
            dest
        })
        .arg(action)
        .arg(if preview { "plan" } else { "apply" })
        .arg(s(o, "revision"))
        .arg(o["ttl"].as_u64().unwrap_or(0))
        .arg(s(o, "kind"))
        .arg(s(o, "member"))
        .arg(s(o, "value"))
        .query_async(conn)
        .await
        .map_err(|_| "请核对 Redis 7 单机及脚本权限，刷新检查结果")?;
    match result.first().map(String::as_str) {
        Some("ok") => {
            Ok(json!({"revision":result.get(1),"kind":result.get(2),"expires":result.get(3)}))
        }
        Some("exists") => Err("目标已存在，未覆盖".into()),
        Some("large") => Err("仅支持不超过 1 MiB 的源键".into()),
        _ => Err("源键已变化、过期或权限不足，请重新预览".into()),
    }
}
