//! Shared Postgres cluster: each project gets its own role + database.
//!
//! Host setup (once): Postgres must listen on the VM gateways and accept them, e.g.
//!   postgresql.conf: listen_addresses = '*'
//!   pg_hba.conf:     host all all 172.16.0.0/16 scram-sha-256
//!
//! Next steps: PgBouncer in front, per-role CONNECTION LIMIT by plan, WAL-G backups,
//! dedicated Postgres microVMs for paid plans.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use proto::HOST_GATEWAY_PLACEHOLDER;
use tokio_postgres::NoTls;

use crate::util::{random_hex, sql_ident};
use crate::ServicesConfig;

pub async fn provision(project: &str, cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    let admin_url = cfg
        .postgres_admin_url
        .as_deref()
        .context("shared Postgres not configured (set CA_POSTGRES_ADMIN_URL)")?;

    let (client, connection) = tokio_postgres::connect(admin_url, NoTls)
        .await
        .context("connecting to the shared Postgres as admin")?;
    let conn_task = tokio::spawn(async move {
        if let Err(e) = connection.await {
            tracing::warn!(error = %e, "postgres admin connection closed");
        }
    });

    // Both values are generated from [a-z0-9_] only, so inlining them in SQL is safe.
    let ident = sql_ident(project);
    let password = random_hex(16)?;

    let role_exists = client
        .query_opt("SELECT 1 FROM pg_roles WHERE rolname = $1", &[&ident])
        .await?
        .is_some();
    let verb = if role_exists { "ALTER" } else { "CREATE" };
    client
        .batch_execute(&format!(
            "{verb} ROLE {ident} WITH LOGIN PASSWORD '{password}' CONNECTION LIMIT 20"
        ))
        .await?;

    let db_exists = client
        .query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&ident])
        .await?
        .is_some();
    if !db_exists {
        client
            .batch_execute(&format!("CREATE DATABASE {ident} OWNER {ident}"))
            .await?;
        client
            .batch_execute(&format!("REVOKE ALL ON DATABASE {ident} FROM PUBLIC"))
            .await?;
    }

    drop(client);
    conn_task.abort();

    let port = cfg.postgres_port;
    let host = HOST_GATEWAY_PLACEHOLDER;
    let mut env = BTreeMap::new();
    env.insert(
        "DATABASE_URL".into(),
        format!("postgres://{ident}:{password}@{host}:{port}/{ident}"),
    );
    env.insert("PGHOST".into(), host.into());
    env.insert("PGPORT".into(), port.to_string());
    env.insert("PGUSER".into(), ident.clone());
    env.insert("PGPASSWORD".into(), password);
    env.insert("PGDATABASE".into(), ident);
    tracing::info!(project, "postgres database ready");
    Ok(env)
}
