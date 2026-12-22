//! Control plane HTTP API (default 127.0.0.1:8080). The CLI and the MCP server talk to this;
//! this talks to host agents.
//!
//!   GET    /health
//!   GET    /projects
//!   POST   /projects                         {name, path}  -> analyze + register
//!   GET    /projects/{name}
//!   DELETE /projects/{name}                  ?delete_data=true also deletes database volumes
//!   POST   /projects/{name}/analyze
//!   POST   /projects/{name}/deploy           {kind?, start_command?, build_command?, port?,
//!                                             vcpus?, mem_mib?}
//!                                            -> 202 + queued deployment; a worker runs it
//!   DELETE /projects/{name}/deploy           stop (and cancel queued deploys)
//!   GET    /projects/{name}/deployments      history, newest first (?limit=20)
//!   GET    /projects/{name}/deployments/{id}
//!   GET    /projects/{name}/logs             ?kind=runtime|build|deploy&deployment=ID&lines=N
//!   GET    /projects/{name}/services         database VMs: address, state, env names
//!   POST   /projects/{name}/services         {kind} -> provision now (also if not detected)
//!   GET    /projects/{name}/services/{kind}
//!   DELETE /projects/{name}/services/{kind}  ?delete_data=true; else the data is kept
//!   GET    /projects/{name}/services/{kind}/logs   the database VM's console
//!   POST   /projects/{name}/services/{kind}/resize  {size_mib}: grow its volume (restarts it)
//!   GET    /projects/{name}/volume           the app's own persistent disk
//!   PUT    /projects/{name}/volume           {mount, size_mib?}; the next deploy mounts it
//!   DELETE /projects/{name}/volume           ?delete_data=true; else the data is kept
//!   POST   /projects/{name}/volume/resize    {size_mib}
//!   GET    /projects/{name}/storage          its bucket for files: usage, limit, env names
//!   PUT    /projects/{name}/storage          {limit_mib?}: add a bucket, or change its limit
//!   DELETE /projects/{name}/storage          ?delete_data=true; else the files are kept
//!   GET    /projects/{name}/backups          of its databases and its volume, newest first;
//!                                            also works after the project was deleted
//!   POST   /projects/{name}/backups          {source?: postgres|...|volume}: back up now
//!   DELETE /projects/{name}/backups/{id}
//!   POST   /projects/{name}/backups/{id}/restore   replaces the data (restarts the VM)
//!   POST   /admin/reconcile                  compare DB with host agents now
//!   POST   /admin/stop-all                   the kill switch: stops every VM, keeps the data
//!
//! State lives in Postgres (`CA_DATABASE_URL`); migrations in `migrations/` run on start.
//! Errors are `{"error", "code", "hint"}` (`proto::ErrorBody`, codes in `proto::error_code`).

mod auth;
pub mod appvolume;
pub mod backups;
pub mod config;
pub mod db;
pub mod dbvm;
pub mod deploy;
pub mod error;
pub mod garage;
pub mod hostagent;
pub mod jobs;
pub mod reconcile;
pub mod routes;
pub mod secrets;
pub mod stop_all;
pub mod storage;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use scheduler::{Host, Scheduler};
use sqlx::PgPool;
use tokio::sync::{Mutex, Notify};
use tokio::task::{AbortHandle, JoinHandle};

pub use config::Config;

pub const LOCAL_HOST: &str = "local";

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: PgPool,
    pub scheduler: Arc<Mutex<Scheduler>>,
    pub http: reqwest::Client,
    /// Wakes an idle worker when a job is queued.
    pub jobs_notify: Arc<Notify>,
    /// Held while a storage VM is created, repaired or removed ([`storage`]).
    pub storage_lock: Arc<Mutex<()>>,
    /// Held during a reconcile and while the kill switch works, so that reconcile never starts
    /// a VM again that is being stopped. Taken before `storage_lock`.
    pub reconcile_lock: Arc<Mutex<()>>,
    /// Deploys in progress, by deployment id; the kill switch ends them.
    pub deploys: Arc<std::sync::Mutex<HashMap<String, AbortHandle>>>,
}

/// A started control plane. Dropping it stops its background tasks.
pub struct Running {
    pub state: AppState,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Connects to the database, migrates it, recovers interrupted jobs, reconciles with the
/// host agents, and starts the job workers and the reconcile loop.
pub async fn start(cfg: Config) -> Result<Running> {
    let db = db::connect(&cfg.database_url).await?;

    let local = Host {
        name: LOCAL_HOST.into(),
        agent_url: cfg.hostagent_url.clone(),
        max_vms: 254,
        running_vms: 0,
    };
    db::upsert_host(&db, &local.name, &local.agent_url, local.max_vms).await?;

    let state = AppState {
        cfg: Arc::new(cfg),
        db,
        scheduler: Arc::new(Mutex::new(Scheduler::new(vec![local]))),
        http: reqwest::Client::new(),
        jobs_notify: Arc::new(Notify::new()),
        storage_lock: Arc::default(),
        reconcile_lock: Arc::default(),
        deploys: Arc::default(),
    };

    let recovered = jobs::recover_interrupted(&state.db).await?;
    if recovered > 0 {
        tracing::warn!(jobs = recovered, "re-queued jobs interrupted by the last shutdown");
    }
    match reconcile::run_once(&state).await {
        Ok(r) => tracing::info!(report = ?r, "startup reconcile"),
        Err(e) => tracing::warn!(error = %format!("{e:#}"), "startup reconcile failed"),
    }

    let mut tasks = jobs::spawn_workers(&state);
    tasks.push(reconcile::spawn_loop(&state));
    tasks.extend(backups::spawn_loop(&state));
    Ok(Running { state, tasks })
}
