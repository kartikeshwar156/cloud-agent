//! The deploy pipeline, run by a job worker:
//! queued -> provisioning (analyze, services) -> booting (host agent) -> running.
//!
//! Still a simple replace: the previous VM is stopped before the new one boots, so there is a
//! short outage. Health-checked, zero-downtime switching is Step 6 of the plan.

use std::path::Path;

use anyhow::{Context, Result};
use proto::{CreateVmRequest, DeploymentStatus as S};
use services::Provisioned;

use crate::{db, hostagent, AppState};

/// Runs the deployment and records a failure on it (status `failed` + the error) if any step
/// fails. The error is also returned so the job is marked failed.
pub async fn execute(st: &AppState, deployment_id: &str) -> Result<()> {
    match run(st, deployment_id).await {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = format!("{e:#}");
            db::transition_deployment(&st.db, deployment_id, &[S::Queued, S::Provisioning, S::Booting], S::Failed, Some(&msg))
                .await?;
            Err(e)
        }
    }
}

async fn run(st: &AppState, id: &str) -> Result<()> {
    let Some(row) = db::get_deployment(&st.db, id).await? else {
        tracing::info!(deployment = id, "deployment no longer exists (project deleted); skipping");
        return Ok(());
    };
    // Cancelled, or already finished before a crash interrupted the job.
    if !db::transition_deployment(&st.db, id, &[S::Queued], S::Provisioning, None).await? {
        tracing::info!(deployment = id, status = %row.status, "deployment is not queued; skipping");
        return Ok(());
    }
    let req = row.request.0.clone();
    let name = row.project.clone();

    // ---- provisioning
    let project = db::get_project(&st.db, &name).await?.context("project was deleted")?;
    let manifest = analyzer::analyze(Path::new(&project.path))?;
    db::update_manifest(&st.db, &name, &manifest).await?;
    let start_command = req
        .start_command
        .clone()
        .or_else(|| manifest.start_command.clone())
        .context("no start command detected; deploy again with start_command")?;
    let port = req.port.unwrap_or(manifest.port);

    let mut env = std::collections::BTreeMap::new();
    let mut statuses = Vec::new();
    for service in &manifest.services {
        let provisioned = services::provision(service.kind, &name, &st.cfg.services).await;
        if let Provisioned::Ready { env: service_env, .. } = &provisioned {
            env.extend(service_env.clone());
        }
        let status = provisioned.status();
        db::upsert_service_instance(&st.db, &name, &status).await?;
        statuses.push(status);
    }
    db::set_deployment_services(&st.db, id, &statuses).await?;

    let host = st
        .scheduler
        .lock()
        .await
        .pick()
        .cloned()
        .context("no host has free capacity")?;

    // ---- booting
    db::set_deployment_host(&st.db, id, &host.name).await?;
    db::set_deployment_status(&st.db, id, S::Booting).await?;

    // Simple replace (see module docs).
    stop_current(st, &name).await?;
    // A crash may have left a VM with this id behind; booting must be repeatable.
    hostagent::delete_vm(&st.http, &host.agent_url, id).await?;

    let vm_req = CreateVmRequest {
        id: id.to_string(),
        vcpus: req.vcpus.unwrap_or(1),
        mem_mib: req.mem_mib.unwrap_or(512),
        app_dir: Some(project.path.clone()),
        start_command: Some(start_command),
        port: Some(port),
        env,
    };
    let vm = hostagent::create_vm(&st.http, &host.agent_url, &vm_req).await?;
    st.scheduler.lock().await.record_start(&host.name);

    // TODO edge (Step 9): register `{name}.{apps_domain}` -> `{guest_ip}:{port}` with Caddy.
    let internal_url = format!("http://{}:{port}", vm.guest_ip);
    let public_url = st.cfg.apps_domain.as_ref().map(|d| format!("https://{name}.{d}"));
    db::set_deployment_vm(&st.db, id, &vm, &internal_url, public_url.as_deref()).await?;

    // ---- running
    if db::transition_deployment(&st.db, id, &[S::Booting], S::Running, None).await? {
        db::set_current_deployment(&st.db, &name, Some(id)).await?;
        tracing::info!(deployment = id, %internal_url, "deployment running");
    } else {
        // Something else settled it while we booted; don't leave a VM nobody tracks.
        hostagent::delete_vm(&st.http, &host.agent_url, id).await?;
    }
    Ok(())
}

/// Stops the project's current deployment, if it has one. Returns its id.
pub async fn stop_current(st: &AppState, project: &str) -> Result<Option<String>> {
    let Some(current) = db::get_project(&st.db, project).await?.and_then(|p| p.deployment) else {
        return Ok(None);
    };
    if let Some(vm) = &current.vm {
        let agent_url = agent_url_for(st, current.host.as_deref()).await;
        hostagent::delete_vm(&st.http, &agent_url, &vm.id).await?;
        if let Some(host) = &current.host {
            st.scheduler.lock().await.record_stop(host);
        }
    }
    db::transition_deployment(&st.db, &current.id, &[S::Running], S::Stopped, None).await?;
    db::clear_current_if(&st.db, project, &current.id).await?;
    tracing::info!(deployment = %current.id, "deployment stopped");
    Ok(Some(current.id))
}

/// The host agent URL for a host name, falling back to the configured local host agent.
pub async fn agent_url_for(st: &AppState, host: Option<&str>) -> String {
    let scheduler = st.scheduler.lock().await;
    host.and_then(|h| scheduler.get(h))
        .map(|h| h.agent_url.clone())
        .unwrap_or_else(|| st.cfg.hostagent_url.clone())
}
