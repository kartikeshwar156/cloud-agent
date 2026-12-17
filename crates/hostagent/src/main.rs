//! Host agent: an HTTP API (default 127.0.0.1:7070) for creating and managing microVMs on this
//! machine. Only the control plane should be able to reach it.
//!
//!   GET    /health
//!   GET    /vms
//!   POST   /vms                 CreateVmRequest -> VmInfo
//!   GET    /vms/{id}
//!   GET    /vms/{id}/logs       last 200 lines of the guest serial console
//!   GET    /vms/{id}/ready      one health probe (port open / app active), from the host
//!   POST   /vms/{id}/pause | /resume | /snapshot
//!   DELETE /vms/{id}
//!   POST   /builds              BuildRequest -> BuildResult (runs a build VM, waits for it)
//!   DELETE /builds/{id}         delete an unused build artifact

mod config;
mod error;
mod routes;
mod state;

use anyhow::Result;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cfg = config::Config::from_env()?;
    tracing::info!(?cfg, "starting host agent");

    tokio::fs::create_dir_all(&cfg.work_dir).await?;
    tokio::fs::create_dir_all(&cfg.artifacts_dir).await?;
    network::setup_host_networking(&cfg.protected_ports).await?;

    let state = state::AppState::new(cfg.clone());
    state.clean_leftovers().await;
    tracing::info!(images = ?state.images(), dir = %cfg.images_dir.display(), "runtime images");
    let app = routes::router(state.clone());

    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!("listening on http://{}", cfg.listen);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutting down, stopping all VMs");
        })
        .await?;

    state.shutdown_all().await;
    Ok(())
}
