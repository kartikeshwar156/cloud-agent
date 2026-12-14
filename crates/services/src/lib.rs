//! Managed services that get wired into an app as environment variables.
//!
//! | kind           | status      | plan                                                   |
//! |----------------|-------------|--------------------------------------------------------|
//! | postgres       | working     | shared cluster, one database + role per project        |
//! | redis          | TODO        | Valkey (BSD licensed; Redis itself changed license)    |
//! | mongo          | TODO        | FerretDB on Postgres (MongoDB is SSPL)                 |
//! | mysql          | TODO        | shared MySQL/MariaDB, one database + user per project  |
//! | object_storage | TODO        | Garage / SeaweedFS, or resell R2/B2 at first           |
//! | email          | TODO        | your API in front of SES/Postmark; DKIM/SPF via DNS    |
//! | auth           | TODO        | per-project OIDC issuer on Zitadel or Ory              |
//!
//! Values may contain [`proto::HOST_GATEWAY_PLACEHOLDER`]; the host agent swaps it for the
//! VM's gateway IP, which is where host-run services are reachable from inside the VM.

mod auth;
mod email;
mod mongo;
mod mysql;
mod postgres;
mod redis;
mod storage;
mod util;

use std::collections::BTreeMap;

use proto::ServiceKind;

#[derive(Debug, Clone, Default)]
pub struct ServicesConfig {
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
