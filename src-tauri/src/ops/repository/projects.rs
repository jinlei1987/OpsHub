//! 项目归属、隧道引用和凭据在同一个本机事务内更新。
use super::*;
use crate::{model::Profile, ops::managed, project_keys::Locker};
use rusqlite::TransactionBehavior::Immediate;

const STALE: &str = "资源或关联关系已变化，请刷新项目后重试";
pub(crate) struct Member {
    pub id: String,
    pub(super) profile: Option<Profile>,
    pub asset: Option<Asset>,
    remembered: bool,
}
impl Member {
    fn parent(&self) -> &str {
        match &self.asset {
            Some(a) if a.kind == "ssh" => &a.id,
            Some(a) => &a.via,
            None => self
                .profile
                .as_ref()
                .and_then(|p| p.tunnel.as_ref())
                .map_or("", |t| &t.id),
        }
    }
    fn env(&self) -> &str {
        self.asset
            .as_ref()
            .map_or_else(|| self.profile.as_ref().unwrap().env.as_str(), |a| &a.env)
    }
    pub(super) fn secret(&self) -> Option<(&'static str, &str)> {
        match &self.asset {
            Some(a) if a.kind == "ssh" && !a.key_ref.is_empty() => {
                Some((managed::STORE, &a.key_ref))
            }
            None if self.remembered => Some((keys::DB, &self.id)),
            _ => None,
        }
    }
    fn save(&self, db: &Connection) -> Result<()> {
        let count = if let Some(a) = &self.asset {
            let text=serde_json::to_string(a).map_err(|_|FAILURE)?;
            db.execute(
                "UPDATE dh_ops_asset SET project_id=?2,profile=?3,key_ref=?4,updated_at=CURRENT_TIMESTAMP
                 WHERE id=?1 AND deleted=0 AND user_deleted=0",
                params![self.id,a.project,text,a.key_ref],
            )
        } else {
            let text=serde_json::to_string(self.profile.as_ref().ok_or(STALE)?).map_err(|_|FAILURE)?;
            db.execute(
                "UPDATE dh_connection SET profile=?2,remembered=?3,updated_at=CURRENT_TIMESTAMP
                 WHERE id=?1 AND deleted=0 AND user_deleted=0",
                params![self.id,text,self.remembered],
            )
        }.map_err(|_|FAILURE)?;
        if count != 1 {
            return Err(STALE.into());
        }
        Ok(())
    }
}
pub(super) fn resources(db: &Connection, source: &str) -> Result<Vec<Member>> {
    if !source.is_empty() {
        require_project(db, source)?;
    }
    let mut q = db
        .prepare(
            "SELECT d.id,d.profile,d.remembered FROM dh_connection d
        LEFT JOIN dh_ops_link l ON l.connection_id=d.id AND l.deleted=0 AND l.user_deleted=0
        WHERE d.deleted=0 AND d.user_deleted=0 AND COALESCE(l.project_id,'')=?1",
        )
        .map_err(|_| FAILURE)?;
    let mut result = Vec::new();
    for row in q
        .query_map([source], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })
        .map_err(|_| FAILURE)?
    {
        let (id, text, remembered) = row.map_err(|_| FAILURE)?;
        let p: Profile = serde_json::from_str(&text).map_err(|_| FAILURE)?;
        result.push(Member {
            id,
            profile: Some(p),
            asset: None,
            remembered,
        });
    }
    let mut q=db.prepare("SELECT profile,key_ref,id FROM dh_ops_asset WHERE project_id=?1 AND deleted=0 AND user_deleted=0").map_err(|_|FAILURE)?;
    for item in q
        .query_map([source], |r| Ok((row(r)?, r.get::<_, String>(2)?)))
        .map_err(|_| FAILURE)?
    {
        let (a, id) = item.map_err(|_| FAILURE)?;
        if a.project != source || a.id != id {
            return Err(STALE.into());
        }
        if matches!(a.kind.as_str(), "ssh" | "docker") {
            result.push(Member {
                id,
                profile: None,
                asset: Some(a),
                remembered: false,
            });
        }
    }
    Ok(result)
}
impl Repository {
    pub(crate) fn project_members(&self, project: &str) -> Result<Vec<Member>> {
        resources(&self.open()?, project)
    }
    pub(crate) fn management(&self, project: &str) -> Result<Value> {
        let db = self.open()?;
        let mut q = db
            .prepare(
                "SELECT id,name FROM dh_ops_project
             WHERE deleted=1 AND user_deleted=1 ORDER BY updated_at DESC",
            )
            .map_err(|_| FAILURE)?;
        let archived = q
            .query_map([], |r| {
                Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?}))
            })
            .map_err(|_| FAILURE)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| FAILURE)?;
        if !project.is_empty() {
            require_project(&db, project)?;
        }
        // 只读取已保存的资源 ID，不向前端返回引用、密文或登录信息。
        let mut stmt = db.prepare(
            "SELECT d.id FROM dh_connection d
             LEFT JOIN dh_ops_link l ON d.id=l.connection_id AND l.deleted=0 AND l.user_deleted=0
             JOIN dh_project_secret s ON s.reference=d.id AND s.project_id=?1 AND s.service=?2
             WHERE COALESCE(l.project_id,'')=?1 AND d.remembered=1 AND d.deleted=0 AND d.user_deleted=0
             AND s.deleted=0 AND s.user_deleted=0 AND s.payload IS NOT NULL
             UNION ALL
             SELECT a.id FROM dh_ops_asset a
             JOIN dh_project_secret s ON s.reference=a.key_ref AND s.project_id=a.project_id AND s.service=?3
             WHERE a.project_id=?1 AND a.deleted=0 AND a.user_deleted=0 AND json_extract(a.profile,'$.kind')='ssh'
             AND s.deleted=0 AND s.user_deleted=0 AND s.payload IS NOT NULL"
        ).map_err(|_|FAILURE)?;
        let saved = stmt
            .query_map(params![project, keys::DB, managed::STORE], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|_| FAILURE)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| FAILURE)?;
        Ok(json!({"archived":archived,"saved":saved}))
    }
    pub(crate) fn archive_project(&self, id: &str, restore: bool) -> Result<()> {
        if id.is_empty() || id == DEMO_PROJECT_ID {
            return Err("演示项目不能删除".into());
        }
        let mut db = self.open()?;
        let tx = db
            .transaction_with_behavior(Immediate)
            .map_err(|_| FAILURE)?;
        let in_use = "SELECT EXISTS(SELECT 1 FROM dh_ops_asset
             WHERE project_id=?1 AND deleted=0 AND user_deleted=0)
             OR EXISTS(SELECT 1 FROM dh_ops_link l JOIN dh_connection d ON d.id=l.connection_id
             WHERE l.project_id=?1 AND l.deleted=0 AND l.user_deleted=0 AND d.deleted=0 AND d.user_deleted=0)";
        if !restore
            && tx
                .query_row(in_use, [id], |r| r.get::<_, bool>(0))
                .map_err(|_| FAILURE)?
        {
            return Err("仅可删除空项目，请先处理关联资源".into());
        }
        let updated = tx
            .execute(
                "UPDATE dh_ops_project SET deleted=?2,user_deleted=?2,updated_at=CURRENT_TIMESTAMP
             WHERE id=?1 AND deleted=?3 AND user_deleted=?3",
                params![id, !restore, restore],
            )
            .map_err(|_| FAILURE)?;
        if updated != 1 {
            return Err("项目状态已变化，请刷新".into());
        }
        tx.commit().map_err(|_| FAILURE.into())
    }
    pub(crate) fn forget_secret(&self, source: &str, id: &str) -> Result<Option<Asset>> {
        let mut db = self.open()?;
        let tx = db
            .transaction_with_behavior(Immediate)
            .map_err(|_| FAILURE)?;
        let mut item = resources(&tx, source)?
            .into_iter()
            .find(|m| m.id == id)
            .ok_or(STALE)?;
        let (service, key) = item.secret().ok_or("该资源没有已记住的凭据")?;
        keys::clear(&tx, source, service, key)?;
        let old = item.asset.clone();
        if let Some(a) = &mut item.asset {
            a.key_ref.clear();
            if let Some(ssh) = &mut a.ssh {
                ssh.remember = false;
            }
        }
        item.remembered = false;
        item.save(&tx)?;
        tx.commit().map_err(|_| FAILURE)?;
        Ok(old)
    }
    pub(crate) fn move_group(
        &self,
        vault: &Locker,
        root: &str,
        source: &str,
        target: &str,
        mut members: Vec<String>,
        check: impl Fn(&Member) -> Result<()>,
    ) -> Result<Vec<Asset>> {
        let mut db = self.open()?;
        let tx = db
            .transaction_with_behavior(Immediate)
            .map_err(|_| FAILURE)?;
        let dest = require_project(&tx, target)?;
        if !source.is_empty() {
            super::super::uuid(source)?;
        }
        if dest == source {
            return Err("请选择其他项目".into());
        }
        vault.guard(source)?;
        vault.guard(dest)?;
        let mut rows = resources(&tx, source)?;
        let m = rows.iter().find(|r| r.id == root).ok_or(STALE)?;
        let host = m.parent().to_owned();
        let env = m.env().to_owned();
        // 以单跳链路的入口为组，确保移动后目标主机仍能找到跳板机。
        let routes: std::collections::HashMap<_, _> = rows
            .iter()
            .filter_map(|r| r.asset.as_ref())
            .filter(|a| a.kind == "ssh")
            .map(|a| (a.id.clone(), a.jump().to_owned()))
            .collect();
        let group = |id: &str| {
            routes
                .get(id)
                .filter(|v| !v.is_empty())
                .cloned()
                .unwrap_or_else(|| id.to_owned())
        };
        let entrance = group(&host);
        if !host.is_empty() && !routes.get(&entrance).is_some_and(String::is_empty) {
            return Err(STALE.into());
        }
        rows.retain(|r| r.id == root || (!host.is_empty() && group(r.parent()) == entrance));
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        members.sort();
        if rows.iter().map(|r| &r.id).ne(members.iter())
            || (!host.is_empty()
                && !rows
                    .iter()
                    .any(|r| r.id == host && r.asset.as_ref().is_some_and(|a| a.kind == "ssh")))
        {
            return Err(STALE.into());
        }
        for row in &rows {
            if row.env() != env {
                return Err(STALE.into());
            }
            if let Some(a) = &row.asset {
                a.check()?;
            }
            if let Some(p) = &row.profile {
                Self::check_schedule(&tx, &row.id)?;
                if let Some(t) = &p.tunnel {
                    t.check_project(source)?;
                }
                if self.has_copies(&row.id)? {
                    return Err("请先处理关联数据库的回收副本".into());
                }
            }
            check(row)?;
        }
        let mut old = Vec::new();
        for mut row in rows {
            if let Some((store, key)) = row.secret() {
                vault.transfer(&tx, source, dest, store, key)?;
            }
            if let Some(a) = &mut row.asset {
                if a.kind == "ssh" {
                    old.push(a.clone());
                }
                a.project = dest.to_owned();
            } else {
                link(&tx, &row.id, target)?;
                if let Some(t) = row.profile.as_mut().and_then(|p| p.tunnel.as_mut()) {
                    t.project = dest.to_owned();
                } else {
                    continue;
                }
            }
            row.save(&tx)?;
        }
        tx.commit().map_err(|_| FAILURE)?;
        Ok(old)
    }
}
