//! Database VMs (Phase 2): every project gets its own durable microVM per database kind, with a
//! volume for its data and a fixed IP.
//!
//! ```text
//!  app VM (replaced on every deploy) ──5432──► shop-postgres VM (volume shop-postgres, 172.16.N.2)
//! ```
//!
//! - The password is generated once and kept encrypted ([`crate::secrets`]); a redeploy gets the
//!   same `DATABASE_URL`.
//! - The host agent keeps the VM: it boots it again when it stops or the host agent restarts,
//!   on the same IP. If the VM is gone altogether, reconcile creates it again on its volume and
//!   old network index ([`repair`]).
//! - The app VM gets a link to it: the only way across the VM-to-VM firewall.
//! - The data outlives the VM, the app and (unless asked) the project: [`remove`] deletes the
//!   volume only with `delete_data`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use proto::{error_code, CreateVmRequest, ServiceInfo, ServiceKind, ServiceStatus, VmInfo, VmLink, VolumeMount, VolumeRequest, WorkloadKind};
use scheduler::Host;
use services::vm::{Engine, DATA_MOUNT};
use services::{random_hex, Provisioned as Shared, ServicesMode};

use crate::db::{self, ServiceRow};
use crate::error::Coded;
use crate::{deploy, hostagent, secrets, storage, AppState};

const PROBE_INTERVAL: Duration = Duration::from_millis(500);
/// Console lines put in the error when a database VM does not become ready.
const ERROR_TAIL_LINES: usize = 20;

/// What a deploy gets from one of its services.
pub struct Provisioned {
    pub status: ServiceStatus,
    pub env: BTreeMap<String, String>,
    /// The app VM must be allowed to reach this database VM.
    pub link: Option<VmLink>,
}

pub fn secret_scope(project: &str, kind: ServiceKind) -> String {
    format!("service:{project}:{}", db::kind_str(kind))
}

/// The services a project needs: what the analyzer detected plus what was added by hand.
pub async fn wanted_kinds(st: &AppState, project: &str, detected: &[ServiceKind]) -> Result<Vec<ServiceKind>> {
    let mut kinds: Vec<ServiceKind> = detected.to_vec();
    for row in db::list_services(&st.db, project).await? {
        if let Some(kind) = row.kind().filter(|_| row.requested) {
            kinds.push(kind);
        }
    }
    kinds.sort();
    kinds.dedup();
    Ok(kinds)
}

/// Provisions one service for a deploy on `host`. A database VM that can't start fails the
/// deploy (`service_failed`, or `image_missing`); a shared service that isn't configured is only
/// reported as pending, as before.
pub async fn provision(
    st: &AppState,
    project: &str,
    kind: ServiceKind,
    host: &Host,
    deployment: Option<&str>,
) -> Result<Provisioned> {
    if kind == ServiceKind::ObjectStorage && st.cfg.services.mode == ServicesMode::Vm {
        return storage::provision(st, project, host, None, deployment).await;
    }
    let engine = services::vm::engine(kind).filter(|_| st.cfg.services.mode == ServicesMode::Vm);
    let Some(engine) = engine else {
        let shared = services::provision(kind, project, &st.cfg.services).await;
        let status = shared.status();
        db::upsert_service_instance(&st.db, project, &status).await?;
        let env = match shared {
            Shared::Ready { env, .. } => env,
            Shared::Pending { .. } => BTreeMap::new(),
        };
        return Ok(Provisioned { status, env, link: None });
    };

    let started = Instant::now();
    let (vm, size_mib, created) = ensure_vm(st, project, &engine, host).await?;
    if let Some(d) = deployment {
        let what = if created { "created" } else { "found" };
        db::event(&st.db, d, format!("{}: {what} database VM {} at {}:{}; waiting until it is ready", engine.name, vm.id, vm.guest_ip, engine.port)).await;
    }
    wait_ready(st, project, &engine, host, &vm).await?;

    let password = password(st, project, kind).await?;
    let env = engine.app_env(project, &vm.guest_ip, &password);
    let names: Vec<String> = env.keys().cloned().collect();
    let detail = format!(
        "database VM {} at {}:{} ({}); injected {}",
        vm.id,
        vm.guest_ip,
        engine.port,
        engine.image,
        names.join(", ")
    );
    record(st, project, &engine, host, &vm, size_mib, names, true, &detail).await?;
    if let Some(d) = deployment {
        db::event(&st.db, d, format!("{}: ready after {:.1}s", engine.name, started.elapsed().as_secs_f64())).await;
    }
    Ok(Provisioned {
        status: ServiceStatus { kind, ready: true, detail },
        env,
        link: Some(VmLink { vm: vm.id.clone(), port: engine.port }),
    })
}

async fn password(st: &AppState, project: &str, kind: ServiceKind) -> Result<String> {
    secrets::get_or_create(&st.db, &st.cfg.secret_key, &secret_scope(project, kind), "password", || random_hex(24)).await
}

/// The volume and the durable VM exist on `host` (created if needed, on the old network index).
/// Also returns the volume's size in MiB, and whether the VM was created now. Does not wait for
/// it to be ready.
pub async fn ensure_vm(st: &AppState, project: &str, engine: &Engine, host: &Host) -> Result<(VmInfo, u32, bool)> {
    let agent = host.agent_url.as_str();
    let id = engine.vm_id(project);
    let password = password(st, project, engine.kind).await?;
    let row = db::get_service(&st.db, project, engine.kind).await?;
    let size_mib = row.as_ref().and_then(|r| r.size_mib).map_or(engine.volume_mib, |s| s as u32);

    // A volume kept from before may be larger than asked: its real size counts.
    let size_mib = hostagent::create_volume(&st.http, agent, &VolumeRequest { id: id.clone(), size_mib })
        .await
        .map_err(|e| Coded::err(error_code::SERVICE_FAILED, format!("creating volume {id}: {e:#}")))?
        .size_mib;

    if let Some(vm) = hostagent::get_vm(&st.http, agent, &id).await? {
        return Ok((vm, size_mib, false));
    }
    let req = CreateVmRequest {
        id: id.clone(),
        kind: WorkloadKind::Service,
        vcpus: engine.vcpus,
        mem_mib: engine.mem_mib,
        image: Some(engine.image.to_string()),
        artifact: None,
        app_dir: None,
        start_command: Some(engine.start_command.to_string()),
        port: Some(engine.port),
        env: engine.vm_env(project, &password),
        durable: true,
        volumes: vec![VolumeMount { volume: id.clone(), mount: DATA_MOUNT.to_string() }],
        links: vec![],
        index: row.as_ref().and_then(|r| r.net_index).and_then(|i| u8::try_from(i).ok()),
    };
    match hostagent::create_vm(&st.http, agent, &req).await {
        Ok(vm) => {
            let detail = format!("database VM {id} is starting");
            record(st, project, engine, host, &vm, size_mib, vec![], false, &detail).await?;
            tracing::info!(project, vm = %id, ip = %vm.guest_ip, "database VM created");
            Ok((vm, size_mib, true))
        }
        Err(e) => {
            // Another request may have created it meanwhile.
            if let Some(vm) = hostagent::get_vm(&st.http, agent, &id).await? {
                return Ok((vm, size_mib, false));
            }
            if Coded::find(&e).is_some() {
                return Err(e); // image_missing: says which image to build
            }
            Err(Coded::err(error_code::SERVICE_FAILED, format!("starting database VM {id}: {e:#}")))
        }
    }
}

pub async fn wait_ready(st: &AppState, project: &str, engine: &Engine, host: &Host, vm: &VmInfo) -> Result<()> {
    let logs = format!("all in `ca services {project} logs {}`", engine.name);
    let Err(msg) = wait_vm_ready(st, host, vm, "database VM", engine.image, &logs).await else { return Ok(()) };
    let _ = db::set_service_status(&st.db, project, engine.kind, false, &msg).await;
    Err(Coded::err(error_code::SERVICE_FAILED, msg))
}

/// Err: what it is waiting for, and the end of the VM's console.
pub async fn wait_vm_ready(
    st: &AppState,
    host: &Host,
    vm: &VmInfo,
    what: &str,
    image: &str,
    logs: &str,
) -> std::result::Result<(), String> {
    let deadline = Instant::now() + st.cfg.service_timeout;
    let mut last: String;
    loop {
        match hostagent::ready(&st.http, &host.agent_url, &vm.id).await {
            Ok(r) if r.ready => return Ok(()),
            Ok(r) => last = r.detail,
            Err(e) => last = format!("{e:#}"),
        }
        if Instant::now() >= deadline {
            let console = hostagent::logs(&st.http, &host.agent_url, &vm.id).await.map(|l| l.lines).unwrap_or_default();
            let tail = console[console.len().saturating_sub(ERROR_TAIL_LINES)..].join("\n");
            return Err(format!(
                "{what} {} ({image}) was not ready within {}s: {last}\nlast console lines ({logs}):\n{tail}",
                vm.id,
                st.cfg.service_timeout.as_secs(),
            ));
        }
        tokio::time::sleep(PROBE_INTERVAL).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn record(
    st: &AppState,
    project: &str,
    engine: &Engine,
    host: &Host,
    vm: &VmInfo,
    size_mib: u32,
    env_names: Vec<String>,
    ready: bool,
    detail: &str,
) -> Result<()> {
    let env_names = if env_names.is_empty() {
        db::get_service(&st.db, project, engine.kind).await?.map(|r| r.env_names.0).unwrap_or_default()
    } else {
        env_names
    };
    db::record_vm_service(
        &st.db,
        project,
        engine.kind,
        &db::VmService {
            vm_id: &vm.id,
            host: &host.name,
            ip: &vm.guest_ip,
            port: engine.port,
            net_index: vm.index,
            volume: &vm.id,
            size_mib,
            image: engine.image,
            env_names,
            secret_ref: &secret_scope(project, engine.kind),
            ready,
            detail,
        },
    )
    .await
}

/// Reconcile: a database VM the host agent no longer has at all (its saved spec was lost) is
/// created again, on its volume and its old IP. Does not wait for it. Returns whether it acted.
/// Not while it is being removed or after the kill switch: `row` may be older than that, so its
/// status is read again.
pub async fn repair(st: &AppState, row: &ServiceRow, host: &Host) -> Result<bool> {
    let Some(engine) = row.kind().and_then(services::vm::engine) else { return Ok(false) };
    match db::get_service(&st.db, &row.project, engine.kind).await? {
        Some(now) if now.status != db::SERVICE_REMOVING && now.status != db::SERVICE_STOPPED => {}
        _ => return Ok(false),
    }
    let (vm, _, created) = ensure_vm(st, &row.project, &engine, host).await?;
    if created {
        tracing::warn!(project = %row.project, vm = %vm.id, ip = %vm.guest_ip, "database VM was missing; created it again on its volume");
    }
    Ok(created)
}

/// Removes a project's service: its VM (it shuts down cleanly), and with `delete_data` also its
/// volume and password. Without `delete_data` the next provision finds the data again.
pub async fn remove(st: &AppState, row: &ServiceRow, delete_data: bool) -> Result<()> {
    if row.mode == storage::MODE {
        return storage::remove(st, row, delete_data).await;
    }
    if let Some(vm_id) = &row.vm_id {
        db::mark_service_removing(&st.db, &row.project, &row.kind).await?;
        let agent = deploy::agent_url_for(st, row.host.as_deref()).await;
        hostagent::delete_vm(&st.http, &agent, vm_id).await?;
        if delete_data {
            hostagent::delete_volume(&st.http, &agent, row.volume.as_deref().unwrap_or(vm_id)).await?;
        }
    }
    if delete_data {
        if let Some(kind) = row.kind() {
            secrets::delete_scope(&st.db, &secret_scope(&row.project, kind)).await?;
        }
    }
    if let Some(kind) = row.kind() {
        db::delete_service(&st.db, &row.project, kind).await?;
    }
    tracing::info!(project = %row.project, kind = %row.kind, delete_data, "service removed");
    Ok(())
}

/// Deletes the volume and password a database of `project` left behind when it was removed
/// with its data kept. No service row points to them any more, so they are found by name, on
/// every host. False: there was nothing to delete.
pub async fn delete_kept_data(st: &AppState, project: &str, engine: &Engine) -> Result<bool> {
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    let volume = engine.vm_id(project);
    let mut found = false;
    for host in hosts {
        found |= hostagent::delete_volume(&st.http, &host.agent_url, &volume).await?;
    }
    found |= secrets::delete_scope(&st.db, &secret_scope(project, engine.kind)).await? > 0;
    if found {
        tracing::info!(project, %volume, "kept database data deleted");
    }
    Ok(found)
}

/// A service as the API shows it, with its VM's state from the host agent. Never the password.
pub async fn info(st: &AppState, row: &ServiceRow) -> ServiceInfo {
    let engine = row.kind().and_then(services::vm::engine);
    let state = match (&row.vm_id, row.mode.as_str()) {
        (Some(vm_id), "vm") => {
            let agent = deploy::agent_url_for(st, row.host.as_deref()).await;
            Some(match hostagent::get_vm(&st.http, &agent, vm_id).await {
                Ok(Some(vm)) => vm.state,
                Ok(None) if row.status == db::SERVICE_STOPPED => "stopped".to_string(),
                Ok(None) => "missing".to_string(),
                Err(_) => "unknown (host agent unreachable)".to_string(),
            })
        }
        (None, storage::MODE) => Some(storage::vm_state(st, row.host.as_deref()).await),
        _ => None,
    };
    let connection = match (engine, &row.ip) {
        (Some(e), Some(ip)) if row.mode == "vm" => Some(e.masked_url(&row.project, ip)),
        (None, Some(ip)) if row.mode == storage::MODE => {
            Some(format!("http://{ip}:{}/{}", row.port.unwrap_or_default(), services::storage::bucket_name(&row.project)))
        }
        _ => None,
    };
    ServiceInfo {
        kind: row.kind().unwrap_or(ServiceKind::Postgres),
        mode: row.mode.clone(),
        ready: row.status == "ready" && state.as_deref() != Some("stopped"),
        detail: row.detail.clone(),
        requested: row.requested,
        vm: row.vm_id.clone(),
        host: row.host.clone(),
        address: row.ip.as_ref().zip(row.port).map(|(ip, p)| format!("{ip}:{p}")),
        state,
        image: row.image.clone(),
        volume: row.volume.clone(),
        size_mib: row.size_mib.map(|s| s as u32),
        env: row.env_names.0.clone(),
        connection,
    }
}

/// Grows a database's volume. Its VM is stopped for it and booted again; waits until it is ready.
pub async fn resize(st: &AppState, row: &ServiceRow, size_mib: u32) -> Result<()> {
    let (Some(kind), Some(volume)) = (row.kind(), &row.volume) else {
        anyhow::bail!("the {} service of {} has no volume", row.kind, row.project);
    };
    let agent = deploy::agent_url_for(st, row.host.as_deref()).await;
    let resized = hostagent::resize_volume(&st.http, &agent, volume, size_mib).await?;
    db::set_service_size(&st.db, &row.project, kind, resized.size_mib).await?;
    wait_ready_again(st, row).await
}

/// After its VM was stopped for a restore or a resize.
pub async fn wait_ready_again(st: &AppState, row: &ServiceRow) -> Result<()> {
    let (Some(engine), Some(vm_id)) = (row.kind().and_then(services::vm::engine), &row.vm_id) else { return Ok(()) };
    let host = match &row.host {
        Some(h) => st.scheduler.lock().await.get(h).cloned(),
        None => None,
    }
    .with_context(|| format!("the host of {vm_id} is not known"))?;
    let Some(vm) = hostagent::get_vm(&st.http, &host.agent_url, vm_id).await? else { return Ok(()) };
    wait_ready(st, &row.project, &engine, &host, &vm).await
}

/// The host a project's database VMs, bucket and app volume are on. The app must run there too: links
/// and disks are local.
pub async fn host_of(st: &AppState, project: &str) -> Result<Option<String>> {
    if let Some(v) = db::get_app_volume(&st.db, project).await? {
        return Ok(Some(v.host));
    }
    Ok(db::list_services(&st.db, project)
        .await
        .context("reading the project's services")?
        .into_iter()
        .find_map(|r| r.host.filter(|_| r.mode == "vm" || r.mode == storage::MODE)))
}
