//! Database engines that run in their own microVM, one per project and kind (Phase 2).
//!
//! This module only describes them (image, port, size, env vars); the control plane creates
//! the volume and the durable VM on a host agent and links the project's app VMs to it.
//!
//! ```text
//!  app VM (replaced each deploy) ──5432──► <project>-postgres VM (volume, fixed IP)
//!                                └─6379──► <project>-valkey VM   (volume, fixed IP)
//! ```
//!
//! The VM gets the credentials as env (`CA_DB_*`); its start script (`images/ca-*.sh`) applies
//! them on every boot, so the control plane's copy (encrypted, in its database) is the truth.

use std::collections::BTreeMap;

use proto::ServiceKind;

use crate::util::sql_ident;

/// Where a database VM mounts its volume (the start scripts expect it here).
pub const DATA_MOUNT: &str = "/var/lib/ca-data";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Engine {
    pub kind: ServiceKind,
    /// Suffix of the VM and volume id: `<project>-<name>`.
    pub name: &'static str,
    /// Image built by `images/build-runtime.sh <image>`.
    pub image: &'static str,
    pub port: u16,
    pub start_command: &'static str,
    pub vcpus: u8,
    pub mem_mib: u32,
    pub volume_mib: u32,
}

pub const POSTGRES: Engine = Engine {
    kind: ServiceKind::Postgres,
    name: "postgres",
    image: "postgres18",
    port: 5432,
    start_command: "/usr/local/bin/ca-postgres",
    vcpus: 1,
    mem_mib: 512,
    volume_mib: 1024,
};

/// Redis-compatible. Valkey, not Redis: Redis is no longer open source (licence change, 2024).
pub const VALKEY: Engine = Engine {
    kind: ServiceKind::Redis,
    name: "valkey",
    image: "valkey9",
    port: 6379,
    start_command: "/usr/local/bin/ca-valkey",
    vcpus: 1,
    mem_mib: 512,
    volume_mib: 512,
};

/// Every engine that runs in its own VM.
pub const ENGINES: [Engine; 2] = [POSTGRES, VALKEY];

/// The engine for a service kind, if it can run in its own VM yet. MySQL and FerretDB (Mongo)
/// follow in Phase 2E/2F; storage, email and auth are not databases.
pub fn engine(kind: ServiceKind) -> Option<Engine> {
    match kind {
        ServiceKind::Postgres => Some(POSTGRES),
        ServiceKind::Redis => Some(VALKEY),
        _ => None,
    }
}

impl Engine {
    /// The database VM's id, also its volume's: `shop` -> `shop-postgres`.
    pub fn vm_id(&self, project: &str) -> String {
        format!("{project}-{}", self.name)
    }

    /// Env of the database VM: what its start script needs.
    pub fn vm_env(&self, project: &str, password: &str) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        env.insert("CA_DB_PASSWORD".into(), password.into());
        if self.kind == ServiceKind::Postgres {
            env.insert("CA_DB_NAME".into(), sql_ident(project));
            env.insert("CA_DB_USER".into(), sql_ident(project));
        }
        env
    }

    /// Env of the project's app VMs. `ip` is the database VM's fixed address.
    pub fn app_env(&self, project: &str, ip: &str, password: &str) -> BTreeMap<String, String> {
        let port = self.port;
        let mut env = BTreeMap::new();
        match self.kind {
            ServiceKind::Postgres => {
                let ident = sql_ident(project);
                env.insert("DATABASE_URL".into(), format!("postgres://{ident}:{password}@{ip}:{port}/{ident}"));
                env.insert("PGHOST".into(), ip.into());
                env.insert("PGPORT".into(), port.to_string());
                env.insert("PGUSER".into(), ident.clone());
                env.insert("PGPASSWORD".into(), password.into());
                env.insert("PGDATABASE".into(), ident);
            }
            ServiceKind::Redis => {
                // `redis://:password@host` works with every client (no username: the default user).
                let url = format!("redis://:{password}@{ip}:{port}/0");
                env.insert("REDIS_URL".into(), url.clone());
                env.insert("VALKEY_URL".into(), url);
                env.insert("REDIS_HOST".into(), ip.into());
                env.insert("REDIS_PORT".into(), port.to_string());
                env.insert("REDIS_PASSWORD".into(), password.into());
            }
            _ => {}
        }
        env
    }

    /// The URL an app uses, with the password masked (safe to show).
    pub fn masked_url(&self, project: &str, ip: &str) -> String {
        let port = self.port;
        match self.kind {
            ServiceKind::Postgres => {
                let ident = sql_ident(project);
                format!("postgres://{ident}:****@{ip}:{port}/{ident}")
            }
            _ => format!("redis://:****@{ip}:{port}/0"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_env_matches_what_the_vm_creates() {
        let e = engine(ServiceKind::Postgres).unwrap();
        assert_eq!(e.vm_id("shop"), "shop-postgres");
        let vm = e.vm_env("shop", "pw1");
        assert_eq!(vm["CA_DB_NAME"], "app_shop");
        assert_eq!(vm["CA_DB_USER"], "app_shop");
        let app = e.app_env("shop", "172.16.3.2", "pw1");
        assert_eq!(app["DATABASE_URL"], "postgres://app_shop:pw1@172.16.3.2:5432/app_shop");
        assert_eq!(app["PGHOST"], "172.16.3.2");
        assert_eq!(e.masked_url("shop", "172.16.3.2"), "postgres://app_shop:****@172.16.3.2:5432/app_shop");
    }

    #[test]
    fn valkey_serves_redis_clients() {
        let e = engine(ServiceKind::Redis).unwrap();
        assert_eq!((e.vm_id("shop").as_str(), e.image, e.port), ("shop-valkey", "valkey9", 6379));
        assert_eq!(e.app_env("shop", "172.16.4.2", "pw")["REDIS_URL"], "redis://:pw@172.16.4.2:6379/0");
        assert!(!e.vm_env("shop", "pw").contains_key("CA_DB_NAME"));
        assert!(engine(ServiceKind::Mysql).is_none(), "Phase 2E");
    }
}
