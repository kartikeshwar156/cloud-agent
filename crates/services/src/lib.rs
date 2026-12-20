//! Managed services that get wired into an app as environment variables.
//!
//! Two modes ([`ServicesMode`], env `CA_SERVICES_MODE`):
//! - `vm` (default): each project gets its own database microVM per kind, with a volume
//!   ([`vm`]: Postgres 18 + pgvector, Valkey 9, MySQL 8.4, FerretDB 2), and a bucket in the
//!   host's storage VM. The control plane runs them.
//! - `shared`: a role + database on one shared server per kind (below).
//!
//! | kind           | vm mode            | shared mode                                    |
//! |----------------|--------------------|------------------------------------------------|
//! | postgres       | working (postgres18) | working: one database + role per project     |
//! | redis          | working (valkey9)  | TODO                                           |
//! | mongo          | working (ferretdb2) | TODO: FerretDB on Postgres (MongoDB is SSPL)  |
//! | mysql          | working (mysql84)  | TODO: one database + user per project        |
//! | object_storage | working (garage2), one shared VM, a bucket per project ([`storage`]) | - |
//! | email          | -                  | TODO: an API in front of SES/Postmark           |
//! | auth           | -                  | TODO: per-project OIDC issuer (Zitadel, Ory)    |
//!
//! Values may contain [`proto::HOST_GATEWAY_PLACEHOLDER`]; the host agent swaps it for the
//! VM's gateway IP, which is where host-run services are reachable from inside the VM.

mod auth;
mod email;
mod mongo;
mod mysql;
mod postgres;
mod redis;
pub mod storage;
mod util;
pub mod vm;

pub use util::random_hex;

use std::collections::BTreeMap;

use proto::ServiceKind;

/// Where a project's databases run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServicesMode {
    /// Their own microVM per project and kind ([`vm`]).
    #[default]
    Vm,
    /// A role on a shared server per kind.
    Shared,
}

impl ServicesMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "vm" => Some(Self::Vm),
            "shared" => Some(Self::Shared),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vm => "vm",
            Self::Shared => "shared",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ServicesConfig {
    pub mode: ServicesMode,
    /// e.g. `postgres://postgres:secret@127.0.0.1:5432/postgres` (env `CA_POSTGRES_ADMIN_URL`).
    pub postgres_admin_url: Option<String>,
    /// Port the shared Postgres listens on, as seen from VMs.
    pub postgres_port: u16,
}

#[derive(Debug, Clone)]
pub enum Provisioned {
    Ready {
        kind: ServiceKind,
        env: BTreeMap<String, String>,
    },
    Pending {
        kind: ServiceKind,
        reason: String,
    },
}

impl Provisioned {
    pub fn status(&self) -> proto::ServiceStatus {
        match self {
            Provisioned::Ready { kind, env } => proto::ServiceStatus {
                kind: *kind,
                ready: true,
                detail: format!("injected {}", env.keys().cloned().collect::<Vec<_>>().join(", ")),
            },
            Provisioned::Pending { kind, reason } => proto::ServiceStatus {
                kind: *kind,
                ready: false,
                detail: reason.clone(),
            },
        }
    }
}

/// Idempotent: calling it again for the same project reuses the database and rotates credentials.
pub async fn provision(kind: ServiceKind, project: &str, cfg: &ServicesConfig) -> Provisioned {
    let result = match kind {
        ServiceKind::Postgres => postgres::provision(project, cfg).await,
        ServiceKind::Redis => redis::provision(project, cfg).await,
        ServiceKind::Mongo => mongo::provision(project, cfg).await,
        ServiceKind::Mysql => mysql::provision(project, cfg).await,
        ServiceKind::ObjectStorage => storage::provision(project, cfg).await,
        ServiceKind::Email => email::provision(project, cfg).await,
        ServiceKind::Auth => auth::provision(project, cfg).await,
    };
    match result {
        Ok(env) => Provisioned::Ready { kind, env },
        Err(e) => {
            tracing::warn!(?kind, project, error = %format!("{e:#}"), "service not provisioned");
            Provisioned::Pending {
                kind,
                reason: format!("{e:#}"),
            }
        }
    }
}
