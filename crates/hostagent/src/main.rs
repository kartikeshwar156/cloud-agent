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
//!   POST   /admin/stop-all      the kill switch: removes every VM, keeps the volumes
//!
//! VMs live on without the host agent: each is saved in `<state>/specs/`, and the next host agent
//! takes it over. One that is not running then (after a reboot, or it crashed meanwhile) is
//! booted again on the same IP, databases first. Durable VMs (`CreateVmRequest.durable`, the
//! databases) are also booted again whenever they exit.

mod backups;
mod config;
mod error;
mod routes;
mod specs;
mod state;
mod volumes;

use std::time::Duration;

use anyhow::{Context, Result};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cfg = config::Config::from_env()?;
    tracing::info!(?cfg, "starting host agent");

    // First of all: with a second host agent on this port, end here, before touching its VMs.
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await.with_context(|| format!("listening on {}", cfg.listen))?;

    for dir in [&cfg.work_dir, &cfg.artifacts_dir, &cfg.volumes_dir, &cfg.backups_dir, &cfg.specs_dir] {
        tokio::fs::create_dir_all(dir).await?;
    }
    network::setup_host_networking(&cfg.protected_ports).await?;

    let state = state::AppState::new(cfg.clone());
    let restored = state.take_over_saved().await?;
    tracing::info!(still_running = restored.running, booting_again = restored.down, "saved VMs");
    network::sync_links(&state.active_links().await).await?;
    state.clean_leftovers().await;
    let supervisor = state.spawn_supervisor();
    tracing::info!(images = ?state.images(), dir = %cfg.images_dir.display(), "runtime images");

    tracing::info!("listening on http://{}", cfg.listen);
    let (closing, mut closed) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, routes::router(state.clone())).with_graceful_shutdown(async move {
        shutdown_signal().await;
        // At once: when the machine goes down, its VMs end too and must not be taken for crashed.
        supervisor.abort();
        let _ = closing.send(true);
    });
    tokio::select! {
        done = server => done?,
        // A build can take many minutes; its VM ends with the host agent.
        _ = async {
            let _ = closed.wait_for(|c| *c).await;
            tokio::time::sleep(CLOSE_WITHIN).await;
        } => tracing::warn!("requests are still open (a build?); not waiting for them"),
    }

    state.finish_work().await;
    if machine_is_going_down().await {
        tracing::info!("the machine is going down: shutting all VMs down; they start again with it");
        state.power_off().await;
    } else {
        tracing::info!("the VMs keep running; the next host agent takes them over");
    }
    Ok(())
}

/// How long open requests may take after the signal to end.
const CLOSE_WITHIN: Duration = Duration::from_secs(20);

/// systemd is stopping everything (reboot or power off), not just this service.
async fn machine_is_going_down() -> bool {
    match tokio::process::Command::new("systemctl").arg("is-system-running").output().await {
        Ok(out) => out.stdout.starts_with(b"stopping"),
        Err(_) => false,
    }
}

/// Ctrl-C (SIGINT), SIGTERM (`kill`, systemd) or SIGHUP (terminal closed). Firecracker runs in
/// its own session, so these reach only the host agent.
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
    let mut hup = signal(SignalKind::hangup()).expect("SIGHUP handler");
    let name = tokio::select! {
        _ = tokio::signal::ctrl_c() => "SIGINT",
        _ = term.recv() => "SIGTERM",
        _ = hup.recv() => "SIGHUP",
    };
    tracing::info!(signal = name, "closing");
}
