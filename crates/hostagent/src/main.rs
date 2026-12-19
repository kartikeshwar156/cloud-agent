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
//!   POST   /vms/{id}/stop        stop cleanly, keep the disk and IP, free the volumes
//!   POST   /vms/{id}/start       boot a stopped VM again as it was
//!   DELETE /vms/{id}             a durable VM shuts down cleanly; its volumes are kept
//!   POST   /builds              BuildRequest -> BuildResult (runs a build VM, waits for it)
//!   DELETE /builds/{id}         delete an unused build artifact
//!   GET    /volumes             persistent disks (databases, app volumes)
//!   POST   /volumes             VolumeRequest -> VolumeInfo (201 new, 200 existing)
//!   GET    /volumes/{id}
//!   DELETE /volumes/{id}        deletes the data; refused while a VM uses it
//!   POST   /volumes/{id}/resize  grow it; the VM that uses it is stopped meanwhile
//!   GET    /backups             copies of volumes, newest first
//!   POST   /backups             CreateBackupRequest -> BackupInfo (the VM is paused meanwhile)
//!   DELETE /backups/{id}
//!   POST   /backups/{id}/restore  replace the volume's data; backs up the current data first
//!
//! Durable VMs (`CreateVmRequest.durable`, the databases) are saved in `<state>/specs/`, booted
//! again when they exit and when the host agent starts, always on the same IP.

mod backups;
mod config;
mod error;
mod routes;
mod specs;
mod state;
mod volumes;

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
    tokio::fs::create_dir_all(&cfg.volumes_dir).await?;
    tokio::fs::create_dir_all(&cfg.backups_dir).await?;
    tokio::fs::create_dir_all(&cfg.specs_dir).await?;
    network::setup_host_networking(&cfg.protected_ports).await?;

    let state = state::AppState::new(cfg.clone());
    // Before anything else: VMs an earlier host agent left running would hold their taps,
    // IPs and volumes. Databases among them get the usual time to shut down cleanly.
    for (pid, socket) in firecracker::find_orphans(&cfg.work_dir) {
        tracing::warn!(pid, socket = %socket.display(), "stopping a VM left running by an earlier host agent");
        let clean = firecracker::stop_orphan(pid, &socket, cfg.stop_grace).await;
        tracing::info!(pid, clean, "stopped the leftover VM");
    }
    state.clean_leftovers().await;
    let restored = state.restore_durable().await?;
    if restored > 0 {
        tracing::info!(vms = restored, "booting durable VMs (databases) again");
    }
    let supervisor = state.spawn_supervisor();
    tracing::info!(images = ?state.images(), dir = %cfg.images_dir.display(), "runtime images");
    let app = routes::router(state.clone());

    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!("listening on http://{}", cfg.listen);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    supervisor.abort();
    state.shutdown_all().await;
    Ok(())
}

/// Ctrl-C (SIGINT), SIGTERM (`kill`, systemd) or SIGHUP (terminal closed): all stop the VMs
/// cleanly. Firecracker runs in its own process group, so these reach only the host agent.
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
    let mut hup = signal(SignalKind::hangup()).expect("SIGHUP handler");
    let name = tokio::select! {
        _ = tokio::signal::ctrl_c() => "SIGINT",
        _ = term.recv() => "SIGTERM",
        _ = hup.recv() => "SIGHUP",
    };
    tracing::info!(signal = name, "shutting down, stopping all VMs");
}
