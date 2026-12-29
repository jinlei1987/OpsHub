//! 项目包只使用类型化的资源清单，不从包内读取 SQL、可执行文件或本机路径。
use super::*;
use crate::{
    model::Profile,
    ops::{managed, valid_name, DEMO_PROJECT},
    project_keys::{portable, Locker},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};
const INVALID: &str = "项目包资源或关联无效，请检查环境和 SSH 隧道";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Package {
    name: String,
    connections: Vec<Exported<Profile>>,
    assets: Vec<Exported<Asset>>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Exported<T> {
    config: T,
    password: Option<String>,
}
impl<T> Drop for Exported<T> {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

pub(crate) fn export(
    repo: &Repository,
    locker: &Locker,
    project: &str,
    proof: Option<&str>,
) -> Result<Package> {
    let name = repo.project_name(project)?;
    locker.export(project, proof, |db, secrets| {
        let mut result = Package {
            name,
            connections: vec![],
            assets: vec![],
        };
        for member in projects::resources(db, project)? {
            let private = member
                .asset
                .as_ref()
                .and_then(|a| a.ssh.as_ref())
                .is_some_and(|s| s.mode == "key");
            let password = match (&secrets, member.secret()) {
                // 天玥本机转发不能迁移到其他机器，凭据也不随项目导出。
                (Some(source), Some((service, id)))
                    if !private && !member.asset.as_ref().is_some_and(|a| a.plink) =>
                {
                    source.load(service, id)?
                }
                _ => None,
            };
            if let Some(config) = member.profile {
                result.connections.push(Exported { config, password });
            } else if let Some(mut config) = member.asset {
                config.key_ref.clear();
                if let Some(s) = &mut config.ssh {
                    s.key_path.clear();
                    s.remember = password.is_some();
                }
                result.assets.push(Exported { config, password });
            }
        }
        result.validate()?;
        Ok(result)
    })
}
impl Package {
    pub(crate) fn pack(&self, pass: &str) -> Result<Vec<u8>> {
        let raw = Zeroizing::new(serde_json::to_vec(self).map_err(|_| INVALID)?);
        portable::encrypt(pass, &raw)
    }
    pub(crate) fn unpack(pass: &str, bytes: &[u8]) -> Result<Self> {
        let plain = portable::decrypt(pass, bytes)?;
        let result: Self = serde_json::from_slice(&plain).map_err(|_| INVALID)?;
        result.validate()?;
        Ok(result)
    }
    fn validate(&self) -> Result<()> {
        valid_name(&self.name)?;
        if self.assets.len() + self.connections.len() > 5000 {
            return Err("单个项目包最多 5000 项资源".into());
        }
        let mut hosts = HashMap::new();
        for item in &self.assets {
            let a = &item.config;
            if Uuid::parse_str(&a.id).is_err()
                || !matches!(a.kind.as_str(), "docker" | "ssh")
                || (a.kind == "docker" && item.password.is_some())
            {
                return Err(INVALID.into());
            }
            // 私钥主机在目标机器重新指定文件。只在结构检查时使用无文件路径的校验分支。
            let mut check = a.clone();
            if let Some(s) = &mut check.ssh {
                if !s.key_path.is_empty()
                    || s.fingerprint.len() > 256
                    || s.fingerprint.chars().any(char::is_control)
                {
                    return Err(INVALID.into());
                }
                if s.mode == "key" {
                    if item.password.is_some() {
                        return Err(INVALID.into());
                    }
                    s.mode = "password".into();
                }
            } else if item.password.is_some() {
                return Err(INVALID.into());
            }
            check.check()?;
            if hosts.insert(a.id.as_str(), a).is_some() {
                return Err(INVALID.into());
            }
        }
        for a in self
            .assets
            .iter()
            .map(|x| &x.config)
            .filter(|a| !a.via.is_empty())
        {
            let host = hosts.get(a.via.as_str()).ok_or(INVALID)?;
            if host.kind != "ssh" || host.project != a.project || host.env != a.env {
                return Err(INVALID.into());
            }
        }
        for a in self
            .assets
            .iter()
            .map(|v| &v.config)
            .filter(|a| !a.jump().is_empty())
        {
            a.jumps(|id| Ok((*hosts.get(id).ok_or(INVALID)?).clone()))?;
        }
        for item in &self.connections {
            let p = &item.config;
            p.validate()?;
            if let Some(t) = &p.tunnel {
                t.check(hosts.get(t.id.as_str()).ok_or(INVALID)?, &p.env)?;
            }
        }
        Ok(())
    }
    pub(crate) fn summary(&self) -> Value {
        let ssh = self
            .assets
            .iter()
            .filter(|a| a.config.kind == "ssh")
            .count();
        let private = self
            .assets
            .iter()
            .filter(|a| a.config.ssh.as_ref().is_some_and(|s| s.mode == "key"))
            .count();
        let credentials = self.assets.iter().filter(|a| a.password.is_some()).count()
            + self
                .connections
                .iter()
                .filter(|a| a.password.is_some())
                .count();
        let drivers = self
            .connections
            .iter()
            .filter(|a| !a.config.driver_id.is_empty())
            .count();
        json!({"name":self.name,"connections":self.connections.len(),"ssh":ssh,"docker":self.assets.len()-ssh,"credentials":credentials,"private":private,"drivers":drivers})
    }
    pub(crate) fn install(mut self, locker: &Locker, name: &str, pass: &str) -> Result<Value> {
        valid_name(name)?;
        if matches!(name, DEMO_PROJECT | "未分组") {
            return Err("请使用新的项目名称".into());
        }
        self.validate()?;
        let next = || Uuid::new_v4().to_string();
        let p = next();
        let ids: HashMap<_, _> = self
            .assets
            .iter()
            .map(|v| (v.config.id.clone(), next()))
            .collect();
        let recovery = locker.import_new(&p, name, pass, |db, secrets| {
            for item in &mut self.assets {
                let a = &mut item.config;
                a.id = ids.get(&a.id).ok_or(INVALID)?.clone();
                a.project.clone_from(&p);
                if let Some(s) = a.ssh.as_mut().filter(|s| !s.jump.is_empty()) {
                    s.jump = ids.get(&s.jump).ok_or(INVALID)?.clone();
                }
                if !a.via.is_empty() {
                    a.via = ids.get(&a.via).ok_or(INVALID)?.clone();
                }
                if let Some(s) = &mut a.ssh {
                    s.remember = item.password.is_some();
                }
                if let Some(secret) = &item.password {
                    a.key_ref = next();
                    secrets.save(managed::STORE, &a.key_ref, secret)?;
                }
                db.execute(
                    "INSERT INTO dh_ops_asset(id,project_id,profile,key_ref) VALUES(?1,?2,?3,?4)",
                    params![
                        a.id,
                        p,
                        serde_json::to_string(a).map_err(|_| INVALID)?,
                        a.key_ref
                    ],
                )
                .map_err(|_| FAILURE)?;
            }
            for item in &mut self.connections {
                let id = next();
                if let Some(t) = &mut item.config.tunnel {
                    t.id = ids.get(&t.id).ok_or(INVALID)?.clone();
                    t.project.clone_from(&p);
                }
                if let Some(value) = &item.password {
                    secrets.save(keys::DB, &id, value)?;
                }
                db.execute(
                    "INSERT INTO dh_connection(id,profile,remembered) VALUES(?1,?2,?3)",
                    params![
                        id,
                        serde_json::to_string(&item.config).map_err(|_| INVALID)?,
                        item.password.is_some()
                    ],
                )
                .map_err(|_| FAILURE)?;
                link(db, &id, &p)?;
            }
            Ok(())
        })?;
        Ok(json!({"id":p,"recovery":recovery}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tunnel::Route;
    fn fresh() -> String {
        Uuid::new_v4().to_string()
    }
    fn fixture() -> Package {
        let ssh = Asset {
            id: fresh(),
            kind: "ssh".into(),
            user: "guest".into(),
            env: "dev".into(),
            name: "测试主机".into(),
            host: "localhost".into(),
            port: 22,
            ssh: Some(managed::Options {
                mode: "password".into(),
                fingerprint: "test-pin".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let docker = Asset {
            id: fresh(),
            via: ssh.id.clone(),
            kind: "docker".into(),
            env: "dev".into(),
            name: "引擎".into(),
            ..Default::default()
        };
        let profile = Profile {
            kind: "mysql".into(),
            name: "测试数据库".into(),
            env: "dev".into(),
            host: "localhost".into(),
            port: 3306,
            tunnel: Some(Route {
                id: ssh.id.clone(),
                project: String::new(),
                host: ssh.host.clone(),
                port: ssh.port,
                user: ssh.user.clone(),
                fingerprint: "test-pin".into(),
                target_id: None,
            }),
            ..Default::default()
        };
        Package {
            name: "迁移源".into(),
            connections: vec![Exported {
                config: profile,
                password: Some(fresh()),
            }],
            assets: vec![
                Exported {
                    config: ssh,
                    password: Some(fresh()),
                },
                Exported {
                    config: docker,
                    password: None,
                },
            ],
        }
    }
    fn db(dir: &tempfile::TempDir) -> (Repository, Locker) {
        let r = Repository(dir.path().join("test.sqlite"));
        r.init().unwrap();
        r.init_ops().unwrap();
        let l = Locker::new(Repository(r.0.clone())).unwrap();
        (r, l)
    }
    #[test]
    fn portable_package_isolated_round_trip_and_rollback() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let (repo, l) = db(&one);
        let (dest, other) = db(&two);
        let (old, pass, new) = (fresh(), fresh(), fresh());
        let data = fixture();
        let value = data.connections[0].password.clone().unwrap();
        let id = data.install(&l, "迁移源", &old).unwrap();
        let source = id["id"].as_str().unwrap();
        assert_eq!(
            export(&repo, &l, source, None).unwrap().summary()["credentials"],
            0
        );
        assert!(export(&repo, &l, source, Some(&new)).is_err());
        let pack = export(&repo, &l, source, Some(&old)).unwrap();
        assert_eq!(pack.summary()["credentials"], 2);
        let mut bytes = pack.pack(&pass).unwrap();
        assert!(!bytes.windows(value.len()).any(|x| x == value.as_bytes()));
        assert!(Package::unpack(&old, &bytes).is_err());
        *bytes.last_mut().unwrap() ^= 1;
        assert!(Package::unpack(&pass, &bytes).is_err());
        *bytes.last_mut().unwrap() ^= 1;
        let data = Package::unpack(&pass, &bytes).unwrap();
        let output = data.install(&other, "迁移目标", &new).unwrap();
        let target = output["id"].as_str().unwrap();
        assert_ne!(source, target);
        let restored = export(&dest, &other, target, Some(&new)).unwrap();
        assert_eq!(restored.summary()["credentials"], 2);
        assert!(restored.connections[0].password.as_deref() == Some(value.as_str()));
        assert_ne!(
            restored.connections[0].config.tunnel.as_ref().unwrap().id,
            pack.connections[0].config.tunnel.as_ref().unwrap().id
        );
        assert!(fixture().install(&other, "迁移目标", &new).is_err());
        dest.open().unwrap().execute_batch("CREATE TRIGGER fail_link BEFORE INSERT ON dh_ops_link BEGIN SELECT RAISE(ABORT,'fixture');END;").unwrap();
        assert!(fixture().install(&other, "回退测试", &new).is_err());
        let c = dest.open().unwrap();
        for (table, count) in [
            ("dh_ops_asset", 2),
            ("dh_project_key", 1),
            ("dh_project_secret", 2),
            ("dh_project_recovery", 1),
            ("dh_connection", 1),
            ("dh_ops_project", 1),
        ] {
            assert_eq!(
                c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i32>(0))
                    .unwrap(),
                count
            );
        }
    }
    #[test]
    fn portable_rejects_mismatches_and_local_paths() {
        let mut data = fixture();
        data.assets[1].config.env = "prod".into();
        assert!(data.validate().is_err());
        let mut data = fixture();
        data.connections[0].config.tunnel.as_mut().unwrap().id = fresh();
        assert!(data.validate().is_err());
        let mut data = fixture();
        data.assets[0].config.ssh.as_mut().unwrap().key_path = "foreign".into();
        assert!(data.validate().is_err());
    }
}
