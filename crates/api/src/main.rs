//! Control plane HTTP API (default 127.0.0.1:8080). The CLI and the MCP server talk to this;
//! this talks to host agents.
//!
//!   GET    /health
//!   GET    /projects
//!   POST   /projects                  {name, path}  -> analyze + register
//!   GET    /projects/{name}
//!   DELETE /projects/{name}
//!   POST   /projects/{name}/analyze
//!   POST   /projects/{name}/deploy    {start_command?, port?, vcpus?, mem_mib?}
//!   DELETE /projects/{name}/deploy
//!   GET    /projects/{name}/logs
//!
//! State is in memory for now; next step is Postgres (`sqlx`), see `migrations/0001_init.sql`.

mod auth;
mod config;
mod error;
mod routes;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use proto::Project;
use scheduler::{Host, Scheduler};
use tokio::sync::Mutex;
use tracing_subscriber::EnvFilter;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<config::Config>,
    pub projects: Arc<Mutex<HashMap<String, Project>>>,
    pub scheduler: Arc<Mutex<Scheduler>>,
    pub http: reqwest::Client,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cfg = config::Config::from_env();
    if cfg.api_token.is_none() {
        tracing::warn!("CA_API_TOKEN not set: the API accepts unauthenticated requests");
    }

    let scheduler = Scheduler::new(vec![Host {
        name: "local".into(),
        agent_url: cfg.hostagent_url.clone(),
        max_vms: 254,
        running_vms: 0,
    }]);

    let state = AppState {
        cfg: Arc::new(cfg.clone()),
        projects: Arc::new(Mutex::new(HashMap::new())),
        scheduler: Arc::new(Mutex::new(scheduler)),
        http: reqwest::Client::new(),
    };

    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!("control plane listening on http://{}", cfg.listen);
    axum::serve(listener, routes::router(state)).await?;
    Ok(())
}
