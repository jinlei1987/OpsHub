use crate::{privacy::safe_text, recycle::check_target, service::Service, vault::Snapshot};
use redis::aio::MultiplexedConnection;
use serde::{Deserialize, Serialize};
use serde_json::json;
type Result<T> = std::result::Result<T, String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    name: String,
    kind: String,
    key: String,
    before: String,
    after: String,
    expires: i64,
    revision: String,
}
// 原子核对正在编辑的成员，列表还要核对整个序列，避免插队后写到同值的另一行。
const EDIT: &str = r#"
local k,t,f,a,b=KEYS[1],ARGV[1],ARGV[2],ARGV[3],ARGV[4]
if redis.call('TYPE',k).ok~=t or redis.call('PEXPIRETIME',k)~=tonumber(ARGV[5]) or redis.call('MEMORY','USAGE',k)>1048576 then return 0 end
if t=='hash' and redis.call('HGET',k,f)==a then
 redis.call('HSET',k,f,b)
elseif t=='list' and redis.call('LINDEX',k,f)==a and redis.sha1hex(redis.call('DUMP',k))==ARGV[6] then
 redis.call('LSET',k,f,b)
elseif t=='zset' and tonumber(redis.call('ZSCORE',k,f))==tonumber(a) and tonumber(a)~=tonumber(b) then
 redis.call('ZADD',k,'XX',b,f)
elseif t=='set' and redis.call('SISMEMBER',k,a)==1 and redis.call('SISMEMBER',k,b)==0 and redis.acl_check_cmd('SREM',k,a) then
 redis.call('SADD',k,b)
 redis.call('SREM',k,a)
else return 0 end
return 1
"#;
impl Member {
    fn validate(&self) -> Result<()> {
        if self.before == self.after
            || !safe_text(&self.name)
            || [&self.key, &self.before, &self.after]
                .iter()
                .any(|s| !safe_text(s) || s.len() > 4096)
            || !match self.kind.as_str() {
                "hash" => true,
                "list" => self.key.parse::<u32>().is_ok() && self.revision.len() == 40,
                "zset" => [&self.before, &self.after]
                    .iter()
                    .all(|s| s.parse::<f64>().is_ok_and(f64::is_finite)),
                "set" => self.key == self.before,
                _ => false,
            }
        {
            return Err("请核对成员、类型、分数与修改内容".into());
        }
        Ok(())
    }
    async fn apply(&self, conn: &mut MultiplexedConnection) -> Result<bool> {
        redis::cmd("EVAL")
            .arg(EDIT)
            .arg(1)
            .arg(&self.name)
            .arg(&self.kind)
            .arg(&self.key)
            .arg(&self.before)
            .arg(&self.after)
            .arg(self.expires)
            .arg(&self.revision)
            .query_async(conn)
            .await
            .map_err(|_| "结果待核实，请检查成员和回收副本".into())
    }
}
impl Service {
    pub(crate) async fn change_member(&self, id: &str, c: Member, password: &str) -> Result<()> {
        let _lock = self.bin.lock.try_lock().map_err(|_| "有操作正在进行")?;
        let (p, saved) = self.db.scoped(id)?;
        check_target(&p, &c.name)?;
        c.validate()?;
        if password.is_empty() || self.session_secret(id, saved)? != password {
            return Err("连接密码不正确".into());
        }
        let (mut conn, _lease) = self.verified(&p, password).await?;
        let mut undo = serde_json::to_value(&c).map_err(|_| "无法备份")?;
        if c.kind == "list" {
            // 保存列表逻辑内容，恢复时校验除目标位置外的内容与初始位置完全一致。
            let rows: Vec<Vec<u8>>=redis::cmd("EVAL").arg("if redis.call('MEMORY','USAGE',KEYS[1])>1048576 or redis.sha1hex(redis.call('DUMP',KEYS[1]))~=ARGV[1] then return {} end return redis.call('LRANGE',KEYS[1],0,-1)").arg(1).arg(&c.name).arg(&c.revision).query_async(&mut conn).await.map_err(|_|"列表读取失败")?;
            let index = c.key.parse::<usize>().map_err(|_| "索引无效")?;
            if rows.get(index) != Some(&c.before.as_bytes().to_vec()) {
                return Err("列表已变化".into());
            }
            undo["revision"] = json!(list_revision(&rows));
        }
        let item = self.stage_change(
            id,
            &Snapshot {
                name: c.name.clone(),
                value: vec![],
                ttl: -1,
                edit: Some(json!({"kind":"redisMember","change":undo})),
            },
        )?;
        if !c.apply(&mut conn).await? {
            self.db.finish(&item, false)?;
            return Err("成员或到期时间已变化、目标重复或权限不足".into());
        }
        self.db.mark_deleted(&item)
    }
    pub(crate) async fn restore_member(&self, id: &str, item: &str, snap: Snapshot) -> Result<()> {
        let mut c: Member = serde_json::from_value(snap.edit.ok_or("副本缺失")?["change"].clone())
            .map_err(|_| "副本无效")?;
        let (p, saved) = self.db.scoped(id)?;
        check_target(&p, &c.name)?;
        let (mut conn, _lease) =
            crate::adapters::redis_connection(self, &p, &self.session_secret(id, saved)?).await?;
        if c.kind == "list" {
            let(rev,mut rows):(String,Vec<Vec<u8>>)=redis::cmd("EVAL").arg("if redis.call('MEMORY','USAGE',KEYS[1])>1048576 then return nil end return {redis.sha1hex(redis.call('DUMP',KEYS[1])),redis.call('LRANGE',KEYS[1],0,-1)}").arg(1).arg(&c.name).query_async(&mut conn).await.map_err(|_|"列表不可用")?;
            let index = c.key.parse::<usize>().map_err(|_| "索引无效")?;
            *rows.get_mut(index).ok_or("索引已变化")? = c.before.as_bytes().to_vec();
            if list_revision(&rows) != c.revision {
                return Err("列表已变化".into());
            }
            c.revision = rev;
        }
        std::mem::swap(&mut c.before, &mut c.after);
        if c.kind == "set" {
            c.key.clone_from(&c.before)
        }
        c.validate()?;
        self.db.read_copy(item)?;
        if !c.apply(&mut conn).await? {
            return Err("成员或到期时间已变化，已停止恢复".into());
        }
        self.db.finish(item, true)
    }
}
fn list_revision(rows: &[Vec<u8>]) -> String {
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    for row in rows {
        digest.update(&(row.len() as u64).to_be_bytes());
        digest.update(row);
    }
    format!("{:?}", digest.finish())
}
#[tauri::command]
pub async fn redis_member_update(
    service: tauri::State<'_, Service>,
    id: String,
    change: Member,
    password: String,
) -> Result<()> {
    let target = uuid::Uuid::parse_str(crate::scope::root(&id)).map_err(|_| "连接无效")?;
    let result = crate::recycle::bounded(service.change_member(&id, change, &password)).await;
    crate::audit("redis_member_update", target, result.is_ok());
    result
}
