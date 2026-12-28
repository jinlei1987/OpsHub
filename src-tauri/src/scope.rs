//! 持久连接仍只有一份。子库与模式是资源标识的一部分，不能改变服务器、账号或驱动。
use crate::{model::Profile, repository::Repository};

pub fn root(id: &str) -> &str {
    id.split_once('/').map_or(id, |v| v.0)
}

impl Repository {
    pub fn scoped(&self, id: &str) -> Result<(Profile, bool), String> {
        let (mut profile, saved) = self.get(root(id))?;
        let Some((_, path)) = id.split_once('/') else {
            return Ok((profile, saved));
        };
        let (database, schema) = path
            .split_once('/')
            .map_or((path, None), |(a, b)| (a, Some(b)));
        let allowed = |name: &str| {
            !name.is_empty()
                && name.chars().count() <= 128
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_.$-".contains(c))
        };
        if !matches!(
            profile.kind.as_str(),
            "mysql" | "postgres" | "redis" | "kingbase"
        ) || (profile.kind == "redis"
            && database
                .parse::<u16>()
                .map_or(true, |i| i.to_string() != database))
            || !allowed(database)
            || schema.is_some_and(|s| {
                !matches!(profile.kind.as_str(), "postgres" | "kingbase")
                    || !allowed(s)
                    || s.contains('.')
                    || s.starts_with("pg_")
                    || s == "information_schema"
            })
        {
            return Err("数据库或模式名称无效".into());
        }
        profile.database = database.to_owned();
        profile.schema = schema.unwrap_or_default().to_owned();
        Ok((profile, saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redis_scope_enforces_read_only_and_canonical_db() {
        let svc = crate::tests::service();
        svc.db.init().unwrap();
        let p = Profile {
            kind: "redis".into(),
            env: "local".into(),
            name: "cache".into(),
            host: "localhost".into(),
            port: 6379,
            database: "0".into(),
            read_only: true,
            ..Default::default()
        };
        let id = svc.db.insert(&p, None).unwrap();
        let db = svc.db.scoped(&format!("{id}/1")).unwrap().0;
        assert_eq!(db.database, "1");
        assert!(db.writable().is_err());
        assert_eq!(svc.db.get(&id).unwrap().0.database, "0");
        for suffix in ["01", "-1", "65536", "1/schema", "x", "1?auth"] {
            assert!(svc.db.scoped(&format!("{id}/{suffix}")).is_err())
        }
    }
    #[test]
    fn scoped_connection_preserves_parent_and_recovery_boundary() {
        let svc = crate::tests::service();
        svc.db.init().unwrap();
        svc.db.init_bin().unwrap();
        let p = Profile {
            kind: "postgres".into(),
            name: "test".into(),
            env: "dev".into(),
            host: "localhost".into(),
            port: 5432,
            database: "original".into(),
            ..Default::default()
        };
        let id = svc.db.insert(&p, None).unwrap();
        svc.sessions
            .lock()
            .unwrap()
            .insert(id.clone(), String::new());
        let child = format!("{id}/other/accounting");
        let (target, _) = svc.endpoint(&child).unwrap();
        assert_eq!(
            (target.database.as_str(), target.schema.as_str()),
            ("other", "accounting")
        );
        assert_eq!(svc.db.get(&id).unwrap().0.database, "original");
        assert_eq!(svc.db.list().unwrap().len(), 1);
        for path in [
            "",
            "other/",
            "other?sslmode=disable",
            "other/a/b",
            "other/pg_catalog",
        ] {
            assert!(svc.endpoint(&format!("{id}/{path}")).is_err());
        }
        svc.db.stage("fixture", &child, &[]).unwrap();
        assert!(svc.db.has_copies(&id).unwrap());
        assert!(!svc.db.has_copies(&format!("{id}2")).unwrap());
        let mysql = svc
            .db
            .insert(
                &Profile {
                    kind: "mysql".into(),
                    ..p
                },
                None,
            )
            .unwrap();
        assert!(svc.db.scoped(&format!("{mysql}/other/schema")).is_err());
        std::fs::remove_file(&svc.db.0).unwrap();
    }
    #[test]
    fn kingbase_scope_selects_schema_without_changing_parent() {
        let svc = crate::tests::service();
        svc.db.init().unwrap();
        let p = Profile {
            kind: "kingbase".into(),
            name: "kingbase".into(),
            env: "dev".into(),
            host: "localhost".into(),
            port: 54321,
            database: "AWS7".into(),
            ..Default::default()
        };
        let id = svc.db.insert(&p, None).unwrap();
        let (target, _) = svc.db.scoped(&format!("{id}/AWS7/REPORT")).unwrap();
        assert_eq!(target.database, "AWS7");
        assert_eq!(target.schema, "REPORT");
        assert_eq!(svc.db.get(&id).unwrap().0.database, "AWS7");
        assert!(svc.db.scoped(&format!("{id}/AWS7/pg_catalog")).is_err());
        std::fs::remove_file(&svc.db.0).unwrap();
    }
}
