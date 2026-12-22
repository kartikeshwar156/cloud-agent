//! `ca-api`: the control plane. See `lib.rs` for the routes.

use anyhow::Result;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cfg = api::Config::from_env()?;
    if cfg.api_token.is_none() {
        tracing::warn!("CA_API_TOKEN not set: the API accepts unauthenticated requests");
    }
    let listen = cfg.listen.clone();
    let running = api::start(cfg).await?;

    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("control plane listening on http://{listen}");
    axum::serve(listener, api::routes::router(running.state.clone()))
        .with_graceful_shutdown(async {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            tracing::info!("shutting down; the VMs keep running");
        })
        .await?;
    Ok(())
}
