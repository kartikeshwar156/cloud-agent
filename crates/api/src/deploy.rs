//! The deploy pipeline, run by a job worker:
//!
//! ```text
//! queued -> provisioning (analyze, pick a host, start the project's database VMs)
//!        -> building     (only if there is a build command: a build VM installs dependencies)
//!        -> booting      (a VM boots from the build artifact, then must pass its health check)
//!        -> running      (it becomes the project's current deployment; the previous one stops)
//! ```
//!
//! The previous deployment keeps serving until the new one is healthy, so a deploy that fails
//! (build error, app crash, wrong port) leaves the app as it was. Switching is still not
//! seamless for clients: the new VM has a new IP until the edge proxy (Phase 3) routes the URL.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use proto::{
    error_code, BuildRequest, BuildSummary, CreateVmRequest, Deployment, DeploymentStatus as S, LogKind,
    ReadyResponse, WorkloadKind,
};
use crate::error::Coded;
use crate::{db, dbvm, hostagent, AppState};

/// Console lines kept when a new VM fails its health check.
const FAILED_CONSOLE_LINES: usize = 50;
/// Of those, the last few are put in the deployment's `error`.
const ERROR_TAIL_LINES: usize = 15;
const PROBE_INTERVAL: Duration = Duration::from_millis(500);

/// Runs the deployment and records a failure on it (status `failed`, the error and its code)
/// if any step fails. The error is also returned so the job is marked failed.
pub async fn execute(st: &AppState, deployment_id: &str) -> Result<()> {
    match run(st, deployment_id).await {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = format!("{e:#}");
            let code = Coded::find(&e).map_or(error_code::DEPLOY_FAILED, |c| c.code);
            if db::fail_deployment(&st.db, deployment_id, &S::IN_PROGRESS, &msg, code).await? {
                db::event(&st.db, deployment_id, format!("failed ({code})")).await;
            }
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
    if !db::transition_deployment(&st.db, id, &[S::Queued], S::Provisioning).await? {
        tracing::info!(deployment = id, status = %row.status, "deployment is not queued; skipping");
        return Ok(());
    }
    let req = row.request.0.clone();
    let name = row.project.clone();
    let kind = req.kind.unwrap_or_default();

    // ---- provisioning
    let project = db::get_project(&st.db, &name).await?.context("project was deleted")?;
    let manifest = analyzer::analyze(Path::new(&project.path))?;
    db::update_manifest(&st.db, &name, &manifest).await?;
    let start_command = req
        .start_command
        .clone()
        .or_else(|| manifest.start_command.clone())
        .ok_or_else(|| Coded::err(error_code::NO_START_COMMAND, "no start command detected; deploy again with start_command"))?;
    // `service` is for database VMs; the API refuses it for deploys.
    let port = match kind {
        WorkloadKind::Web | WorkloadKind::Service => Some(req.port.unwrap_or(manifest.port)),
        WorkloadKind::Worker => None,
    };
    let build_command = match req.build_command.as_deref().map(str::trim) {
        Some("") => None,
        Some(cmd) => Some(cmd.to_string()),
        None => manifest.build_command.clone(),
    };
    let image = manifest.image.clone();

    // The app runs where its database VMs are: the link between them is a local firewall rule.
    let db_host = dbvm::host_of(st, &name).await?;
    let host = {
        let scheduler = st.scheduler.lock().await;
        match db_host.as_deref().and_then(|h| scheduler.get(h)) {
            Some(h) => Some(h.clone()),
            None => scheduler.pick().cloned(),
        }
    }
    .ok_or_else(|| Coded::err(error_code::NO_CAPACITY, "no host has free capacity"))?;
    db::set_deployment_host(&st.db, id, &host.name).await?;
    let agent = host.agent_url.as_str();

    // Each database VM is created once and then reused; the deploy waits until it is ready.
    let detected: Vec<proto::ServiceKind> = manifest.services.iter().map(|s| s.kind).collect();
    let mut env = std::collections::BTreeMap::new();
    let mut statuses = Vec::new();
    let mut links = Vec::new();
    for kind in dbvm::wanted_kinds(st, &name, &detected).await? {
        let provisioned = match dbvm::provision(st, &name, kind, &host, Some(id)).await {
            Ok(p) => p,
            Err(e) => {
                let failed = proto::ServiceStatus { kind, ready: false, detail: format!("{e:#}") };
                statuses.push(failed);
                db::set_deployment_services(&st.db, id, &statuses).await?;
                return Err(e);
            }
        };
        env.extend(provisioned.env);
        links.extend(provisioned.link);
        statuses.push(provisioned.status);
    }
    db::set_deployment_services(&st.db, id, &statuses).await?;

    // ---- building (the current deployment keeps serving meanwhile)
    let artifact = match &build_command {
        Some(command) => {
            if !db::transition_deployment(&st.db, id, &[S::Provisioning], S::Building).await? {
                return Ok(());
            }
            db::event(
                &st.db,
                id,
                format!("building on {} with image {}: {command}", host.name, image.as_deref().unwrap_or("base")),
            )
            .await;
            build(st, agent, id, image.clone(), &project.path, command).await?;
            if !db::transition_deployment(&st.db, id, &[S::Building], S::Booting).await? {
                let _ = hostagent::delete_build(&st.http, agent, id).await;
                return Ok(());
            }
            Some(id.to_string())
        }
        None => {
            if !db::transition_deployment(&st.db, id, &[S::Provisioning], S::Booting).await? {
                return Ok(());
            }
            None
        }
    };

    // ---- booting
    // A crash may have left a VM with this id behind; booting must be repeatable.
    hostagent::delete_vm(&st.http, agent, id).await?;
    let vm_req = CreateVmRequest {
        id: id.to_string(),
        kind,
        vcpus: req.vcpus.unwrap_or(1),
        mem_mib: req.mem_mib.unwrap_or(512),
        image: if artifact.is_some() { None } else { image },
        artifact: artifact.clone(),
        app_dir: Some(project.path.clone()),
        start_command: Some(start_command),
        port,
        env,
        durable: false,
        volumes: vec![],
        links,
        index: None,
    };
    let vm = match hostagent::create_vm(&st.http, agent, &vm_req).await {
        Ok(vm) => vm,
        Err(e) => {
            if artifact.is_some() {
                let _ = hostagent::delete_build(&st.http, agent, id).await;
            }
            return Err(with_default_code(e, error_code::BOOT_FAILED));
        }
    };
    st.scheduler.lock().await.record_start(&host.name);

    // TODO edge (Phase 3): register `{name}.{apps_domain}` -> `{guest_ip}:{port}` with Caddy.
    let internal_url = port.map(|p| format!("http://{}:{p}", vm.guest_ip));
    let public_url = match (kind, &st.cfg.apps_domain) {
        (WorkloadKind::Web, Some(d)) => Some(format!("https://{name}.{d}")),
        _ => None,
    };
    db::set_deployment_vm(&st.db, id, &vm, internal_url.as_deref(), public_url.as_deref()).await?;
    db::event(&st.db, id, format!("VM booted on {} at {}; waiting for the health check", host.name, vm.guest_ip)).await;

    let started = Instant::now();
    if let Err(e) = wait_healthy(st, agent, id, kind, port).await {
        let console = hostagent::logs(&st.http, agent, id).await.map(|l| l.lines).unwrap_or_default();
        let tail = &console[console.len().saturating_sub(FAILED_CONSOLE_LINES)..];
        db::append_logs(&st.db, id, LogKind::Runtime, tail).await?;
        let short = &tail[tail.len().saturating_sub(ERROR_TAIL_LINES)..];
        let msg = if short.is_empty() {
            e.to_string()
        } else {
            format!("{e}\nlast console lines (all in `ca logs {name} --deployment {id}`):\n{}", short.join("\n"))
        };
        return Err(Coded::err(error_code::HEALTH_CHECK_FAILED, msg));
    }
    db::event(&st.db, id, format!("healthy after {:.1}s", started.elapsed().as_secs_f64())).await;

    // ---- running: switch, then retire the previous deployment
    if !db::transition_deployment(&st.db, id, &[S::Booting], S::Running).await? {
        // Something else settled it while we booted; don't leave a VM nobody tracks.
        hostagent::delete_vm(&st.http, agent, id).await?;
        return Ok(());
    }
    let previous = db::get_project(&st.db, &name).await?.and_then(|p| p.deployment);
    db::set_current_deployment(&st.db, &name, Some(id)).await?;
    tracing::info!(deployment = id, url = ?internal_url, "deployment running");
    if let Some(previous) = previous.filter(|p| p.id != id) {
        db::event(&st.db, id, format!("now serving; stopping the previous deployment {}", previous.id)).await;
        if let Err(e) = retire(st, &previous).await {
            tracing::warn!(deployment = %previous.id, error = %format!("{e:#}"), "could not stop the previous VM; reconcile will remove it");
        }
    } else {
        db::event(&st.db, id, "now serving").await;
    }
    Ok(())
}

/// Runs the build on the host; stores its output and summary on the deployment.
async fn build(st: &AppState, agent: &str, id: &str, image: Option<String>, app_dir: &str, command: &str) -> Result<()> {
    let req = BuildRequest {
        id: id.to_string(),
        image: image.clone(),
        app_dir: app_dir.to_string(),
        command: command.to_string(),
        vcpus: 2,
        mem_mib: 2048,
        timeout_secs: st.cfg.build_timeout.as_secs(),
    };
    let result = hostagent::build(&st.http, agent, &req)
        .await
        .map_err(|e| with_default_code(e, error_code::BUILD_FAILED))?;
    db::append_logs(&st.db, id, LogKind::Build, &result.log).await?;
    let summary = BuildSummary {
        image,
        command: command.to_string(),
        ok: result.ok,
        exit_code: result.exit_code,
        duration_ms: result.duration_ms,
    };
    db::set_deployment_build(&st.db, id, &summary).await?;
    let secs = result.duration_ms as f64 / 1000.0;
    if !result.ok {
        let why = result.error.unwrap_or_else(|| "build failed".into());
        let tail = &result.log[result.log.len().saturating_sub(ERROR_TAIL_LINES)..];
        return Err(Coded::err(
            error_code::BUILD_FAILED,
            format!("{why} after {secs:.1}s; last build output (all in `ca logs --kind build`):\n{}", tail.join("\n")),
        ));
    }
    db::event(&st.db, id, format!("build succeeded in {secs:.1}s")).await;
    Ok(())
}

/// Polls the host agent's readiness probe until the app is healthy or the time is up.
/// Web: the port accepts connections. Worker: `ca-app` stays active, without a restart, for
/// `worker_stable`.
async fn wait_healthy(st: &AppState, agent: &str, id: &str, kind: WorkloadKind, port: Option<u16>) -> Result<()> {
    let deadline = Instant::now() + st.cfg.health_timeout;
    let mut stable_since: Option<(Instant, Option<u32>)> = None;
    let mut last: String;
    loop {
        match hostagent::ready(&st.http, agent, id).await {
            Ok(ReadyResponse { exited: true, .. }) => {
                anyhow::bail!("the VM exited while the app was starting");
            }
            Ok(r) => {
                last = r.detail.clone();
                match kind {
                    WorkloadKind::Web | WorkloadKind::Service if r.ready => return Ok(()),
                    WorkloadKind::Web | WorkloadKind::Service => {}
                    WorkloadKind::Worker if r.ready => match stable_since {
                        Some((since, restarts)) if restarts == r.app_restarts => {
                            if since.elapsed() >= st.cfg.worker_stable {
                                return Ok(());
                            }
                        }
                        // First sight, or systemd restarted it since: start counting again.
                        _ => stable_since = Some((Instant::now(), r.app_restarts)),
                    },
                    WorkloadKind::Worker => stable_since = None,
                }
            }
            Err(e) => last = format!("{e:#}"),
        }
        if Instant::now() >= deadline {
            let secs = st.cfg.health_timeout.as_secs();
            anyhow::bail!(match (kind, port) {
                (WorkloadKind::Web, Some(p)) => format!("the app did not answer on port {p} within {secs}s: {last}"),
                _ => format!(
                    "the worker did not stay up for {}s within {secs}s: {last}",
                    st.cfg.worker_stable.as_secs()
                ),
            });
        }
        tokio::time::sleep(PROBE_INTERVAL).await;
    }
}

/// Marks a running deployment stopped, then removes its VM. Marking first means a VM that
/// cannot be removed now is removed by the next reconcile (a stopped deployment's VM is a
/// leftover).
async fn retire(st: &AppState, d: &Deployment) -> Result<()> {
    db::transition_deployment(&st.db, &d.id, &[S::Running], S::Stopped).await?;
    db::clear_current_if(&st.db, &d.project, &d.id).await?;
    if let Some(vm) = &d.vm {
        let agent_url = agent_url_for(st, d.host.as_deref()).await;
        hostagent::delete_vm(&st.http, &agent_url, &vm.id).await?;
        if let Some(host) = &d.host {
            st.scheduler.lock().await.record_stop(host);
        }
    }
    tracing::info!(deployment = %d.id, "deployment stopped");
    Ok(())
}

/// Stops the project's current deployment, if it has one. Returns its id.
pub async fn stop_current(st: &AppState, project: &str) -> Result<Option<String>> {
    let Some(current) = db::get_project(&st.db, project).await?.and_then(|p| p.deployment) else {
        return Ok(None);
    };
    retire(st, &current).await?;
    Ok(Some(current.id))
}

/// The host agent URL for a host name, falling back to the configured local host agent.
pub async fn agent_url_for(st: &AppState, host: Option<&str>) -> String {
    let scheduler = st.scheduler.lock().await;
    host.and_then(|h| scheduler.get(h))
        .map(|h| h.agent_url.clone())
        .unwrap_or_else(|| st.cfg.hostagent_url.clone())
}

/// Keeps a code already in the chain (e.g. `image_missing`), else gives the error `code`.
fn with_default_code(e: anyhow::Error, code: &'static str) -> anyhow::Error {
    if Coded::find(&e).is_some() {
        e
    } else {
        Coded::err(code, format!("{e:#}"))
    }
}
