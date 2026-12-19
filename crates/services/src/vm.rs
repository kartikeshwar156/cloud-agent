//! Database engines that run in their own microVM, one per project and kind (Phase 2).
//!
//! This module only describes them (image, port, size, env vars); the control plane creates
//! the volume and the durable VM on a host agent and links the project's app VMs to it.
//!
//! ```text
//!  app VM (replaced each deploy) ──5432──► <project>-postgres VM (volume, fixed IP)
//!                                └─6379──► <project>-valkey VM   (volume, fixed IP)
//!  also: <project>-mysql (3306) and <project>-ferretdb (27017, for MongoDB apps)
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

/// Oracle's MySQL 8.4 LTS.
pub const MYSQL: Engine = Engine {
    kind: ServiceKind::Mysql,
    name: "mysql",
    image: "mysql84",
    port: 3306,
    start_command: "/usr/local/bin/ca-mysql",
    vcpus: 1,
    mem_mib: 768,
    volume_mib: 2048,
};

/// For MongoDB apps. FerretDB 2 speaks the MongoDB protocol and stores the documents in a
/// Postgres in the same VM. Not MongoDB itself: its licence (SSPL) forbids offering it as a
/// service.
pub const FERRETDB: Engine = Engine {
    kind: ServiceKind::Mongo,
    name: "ferretdb",
    image: "ferretdb2",
    port: 27017,
    start_command: "/usr/local/bin/ca-ferretdb",
    vcpus: 1,
    mem_mib: 768,
    volume_mib: 1024,
};

/// Every engine that runs in its own VM.
pub const ENGINES: [Engine; 4] = [POSTGRES, VALKEY, MYSQL, FERRETDB];

/// A project's app volume, next to its databases' volumes: `shop` -> `shop-data`.
pub fn app_volume_id(project: &str) -> String {
    format!("{project}-data")
}

/// The engine for a service kind. None: storage, email and auth are not databases.
pub fn engine(kind: ServiceKind) -> Option<Engine> {
    ENGINES.into_iter().find(|e| e.kind == kind)
}

impl Engine {
    /// The database VM's id, also its volume's: `shop` -> `shop-postgres`.
    pub fn vm_id(&self, project: &str) -> String {
        format!("{project}-{}", self.name)
    }

    /// Name of the project's database and user.
    fn ident(&self, project: &str) -> String {
        let mut ident = sql_ident(project);
        if self.kind == ServiceKind::Mysql {
            ident.truncate(32); // MySQL's longest user name
        }
        ident
    }

    /// Env of the database VM: what its start script needs.
    pub fn vm_env(&self, project: &str, password: &str) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        env.insert("CA_DB_PASSWORD".into(), password.into());
        if self.kind != ServiceKind::Redis {
            env.insert("CA_DB_NAME".into(), self.ident(project));
            env.insert("CA_DB_USER".into(), self.ident(project));
        }
        env
    }

    /// Env of the project's app VMs. `ip` is the database VM's fixed address.
    pub fn app_env(&self, project: &str, ip: &str, password: &str) -> BTreeMap<String, String> {
        let port = self.port;
        let ident = self.ident(project);
        let url = self.url(project, ip, password);
        let mut env = BTreeMap::new();
        match self.kind {
            ServiceKind::Postgres => {
                env.insert("DATABASE_URL".into(), url);
                env.insert("PGHOST".into(), ip.into());
                env.insert("PGPORT".into(), port.to_string());
                env.insert("PGUSER".into(), ident.clone());
                env.insert("PGPASSWORD".into(), password.into());
                env.insert("PGDATABASE".into(), ident);
            }
            ServiceKind::Redis => {
                env.insert("REDIS_URL".into(), url.clone());
                env.insert("VALKEY_URL".into(), url);
                env.insert("REDIS_HOST".into(), ip.into());
                env.insert("REDIS_PORT".into(), port.to_string());
                env.insert("REDIS_PASSWORD".into(), password.into());
            }
            ServiceKind::Mysql => {
                // A project that also has Postgres keeps Postgres in DATABASE_URL (see deploy.rs).
                env.insert("DATABASE_URL".into(), url.clone());
                env.insert("MYSQL_URL".into(), url);
                env.insert("MYSQL_HOST".into(), ip.into());
                env.insert("MYSQL_PORT".into(), port.to_string());
                env.insert("MYSQL_USER".into(), ident.clone());
                env.insert("MYSQL_PASSWORD".into(), password.into());
                env.insert("MYSQL_DATABASE".into(), ident);
            }
            ServiceKind::Mongo => {
                // The names apps use most; there is no single standard one.
                env.insert("MONGODB_URI".into(), url.clone());
                env.insert("MONGO_URL".into(), url);
                env.insert("MONGODB_DATABASE".into(), ident);
            }
            _ => {}
        }
        env
    }

    fn url(&self, project: &str, ip: &str, password: &str) -> String {
        let (ident, port) = (self.ident(project), self.port);
        match self.kind {
            ServiceKind::Mysql => format!("mysql://{ident}:{password}@{ip}:{port}/{ident}"),
            // Users live in the admin database, as in MongoDB.
            ServiceKind::Mongo => format!("mongodb://{ident}:{password}@{ip}:{port}/{ident}?authSource=admin"),
            // `redis://:password@host` works with every client (no username: the default user).
            ServiceKind::Redis => format!("redis://:{password}@{ip}:{port}/0"),
            _ => format!("postgres://{ident}:{password}@{ip}:{port}/{ident}"),
        }
    }

    /// The URL an app uses, with the password masked (safe to show).
    pub fn masked_url(&self, project: &str, ip: &str) -> String {
        self.url(project, ip, "****")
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
        assert!(engine(ServiceKind::Email).is_none(), "not a database");
    }

    #[test]
    fn mysql_names_fit_its_limits() {
        let e = engine(ServiceKind::Mysql).unwrap();
        assert_eq!((e.vm_id("shop").as_str(), e.image, e.port), ("shop-mysql", "mysql84", 3306));
        let long = "a-project-name-of-32-characters-";
        let vm = e.vm_env(long, "pw");
        assert_eq!(vm["CA_DB_USER"].len(), 32);
        let app = e.app_env(long, "172.16.5.2", "pw");
        assert_eq!(app["MYSQL_USER"], vm["CA_DB_USER"]);
        assert_eq!(app["MYSQL_DATABASE"], vm["CA_DB_NAME"]);
        assert_eq!(e.app_env("shop", "172.16.5.2", "pw")["DATABASE_URL"], "mysql://app_shop:pw@172.16.5.2:3306/app_shop");
    }

    #[test]
    fn ferretdb_serves_mongodb_clients() {
        let e = engine(ServiceKind::Mongo).unwrap();
        assert_eq!((e.vm_id("shop").as_str(), e.image), ("shop-ferretdb", "ferretdb2"));
        let app = e.app_env("shop", "172.16.6.2", "pw");
        assert_eq!(app["MONGODB_URI"], "mongodb://app_shop:pw@172.16.6.2:27017/app_shop?authSource=admin");
        assert!(!app.contains_key("DATABASE_URL"));
        assert!(!e.masked_url("shop", "172.16.6.2").contains("pw"));
    }
}
