use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use proto::{
    BackupInfo, BuildRequest, BuildResult, CreateBackupRequest, CreateVmRequest, LogsResponse, ReadyResponse,
    ResizeVolumeRequest, RestoreResult, SnapshotInfo, StopAllResult, VmInfo, VolumeInfo, VolumeRequest, WorkloadKind,
    SERVICE_READY_FILE,
};
use serde_json::{json, Value};

use crate::error::{self, ApiResult, AppError};
use crate::state::{self, AppState, OpError, ReserveError};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/vms", get(list_vms).post(create_vm))
        .route("/vms/{id}", get(get_vm).delete(delete_vm))
        .route("/vms/{id}/logs", get(vm_logs))
        .route("/vms/{id}/ready", get(vm_ready))
        .route("/builds", post(run_build))
        .route("/builds/{id}", delete(delete_build))
        .route("/vms/{id}/stop", post(stop_vm))
        .route("/vms/{id}/start", post(start_vm))
        .route("/vms/{id}/pause", post(pause_vm))
        .route("/vms/{id}/resume", post(resume_vm))
        .route("/vms/{id}/snapshot", post(snapshot_vm))
        .route("/volumes", get(list_volumes).post(create_volume))
        .route("/volumes/{id}", get(get_volume).delete(delete_volume))
        .route("/volumes/{id}/resize", post(resize_volume))
        .route("/admin/stop-all", post(stop_all))
        .route("/backups", get(list_backups).post(create_backup))
        .route("/backups/{id}", delete(delete_backup))
        .route("/backups/{id}/restore", post(restore_backup))
        .with_state(state)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    let (vms, down) = {
        let inner = st.inner.lock().await;
        (inner.vms.len(), inner.down.len())
    };
    Json(json!({ "ok": true, "vms": vms, "restarting": down, "images": st.images() }))
}

/// Running VMs, and VMs that are down and will be booted again (`state: restarting`).
async fn list_vms(State(st): State<AppState>) -> Json<Vec<VmInfo>> {
    let mut inner = st.inner.lock().await;
    let mut out: Vec<VmInfo> = inner
        .vms
        .values_mut()
        .map(|e| {
            if e.vm.has_exited() {
                e.info.state = "exited".into();
            }
            e.info.clone()
        })
        .collect();
    out.extend(inner.down.values().map(|d| d.info.clone()));
    out.extend(inner.parked.values().map(|p| p.info.clone()));
    out.sort_by_key(|v| v.index);
    Json(out)
}

fn check_id(id: &str) -> ApiResult<()> {
    let valid = !id.is_empty()
        && id.len() <= 48
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(AppError::new(StatusCode::BAD_REQUEST, "id must be 1-48 chars of a-z, 0-9 and '-'"))
    }
}

fn check_size(vcpus: u8, mem_mib: u32) -> ApiResult<()> {
    if vcpus == 0 || mem_mib < 128 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "need vcpus >= 1 and mem_mib >= 128"));
    }
    Ok(())
}

fn check_image(st: &AppState, image: Option<&str>) -> ApiResult<()> {
    st.image_path(image)
        .map(|_| ())
        .map_err(|msg| AppError::with_code(StatusCode::UNPROCESSABLE_ENTITY, error::IMAGE_MISSING, msg))
}

async fn reserve(st: &AppState, id: &str, preferred: Option<u8>, volumes: &[String]) -> ApiResult<u8> {
    st.reserve(id, preferred, volumes).await.map_err(|e| match e {
        ReserveError::Exists(msg) | ReserveError::VolumeBusy(msg) => AppError::new(StatusCode::CONFLICT, msg),
        ReserveError::NoCapacity => AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no free network slots"),
    })
}

fn check_mount(path: &str) -> ApiResult<()> {
    let ok = path.starts_with('/') && path.len() > 1 && !path.contains(char::is_whitespace) && !path.contains("..");
    let reserved = [
        "/", "/app", "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/proc", "/sys", "/dev", "/run", "/tmp", "/var",
        "/boot", "/root",
    ];
    if ok && !reserved.contains(&path.trim_end_matches('/')) {
        Ok(())
    } else {
        Err(AppError::new(StatusCode::BAD_REQUEST, format!("invalid mount point {path:?}")))
    }
}

async fn create_vm(
    State(st): State<AppState>,
    Json(req): Json<CreateVmRequest>,
) -> ApiResult<(StatusCode, Json<VmInfo>)> {
    check_id(&req.id)?;
    check_size(req.vcpus, req.mem_mib)?;
    match &req.artifact {
        Some(artifact) => {
            check_id(artifact)?;
            if !st.artifact_path(artifact).is_file() {
                return Err(AppError::with_code(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    error::ARTIFACT_MISSING,
                    format!("build artifact {artifact} does not exist (not built here, or already booted)"),
                ));
            }
        }
        None => check_image(&st, req.image.as_deref())?,
    }
    for m in &req.volumes {
        check_id(&m.volume)?;
        check_mount(&m.mount)?;
    }
    for l in &req.links {
        check_id(&l.vm)?;
        if l.port == 0 || l.vm == req.id {
            return Err(AppError::new(StatusCode::BAD_REQUEST, format!("invalid link to {}:{}", l.vm, l.port)));
        }
    }
    if req.kind == WorkloadKind::Service && req.port.is_none() {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "a service VM needs a port"));
    }

    let volumes: Vec<String> = req.volumes.iter().map(|m| m.volume.clone()).collect();
    st.wait_until_free(&req.id, &volumes).await;
    let index = reserve(&st, &req.id, req.index, &volumes).await?;
    // In its own task: if the caller disconnects, the boot still finishes and the network
    // slot is released or handed to the VM, never leaked.
    let task = tokio::spawn(async move {
        match st.boot(&req, index).await {
            Ok(mut entry) => {
                // Saved before it can be deleted, so a deleted VM never stays saved.
                st.save_running(&mut entry).await;
                let info = entry.info.clone();
                st.release(&req.id, index, Some(entry)).await;
                Ok(info)
            }
            Err(e) => {
                st.release(&req.id, index, None).await;
                let tap = network::TapConfig::for_index(index).tap_name;
                let _ = network::delete_tap(&tap).await;
                Err(e)
            }
        }
    });
    let info = task.await.map_err(|e| anyhow::anyhow!("boot task failed: {e}"))??;
    Ok((StatusCode::CREATED, Json(info)))
}

/// Runs a build VM and waits for it (minutes, for big dependency trees).
async fn run_build(State(st): State<AppState>, Json(req): Json<BuildRequest>) -> ApiResult<Json<BuildResult>> {
    check_id(&req.id)?;
    check_size(req.vcpus, req.mem_mib)?;
    check_image(&st, req.image.as_deref())?;
    if req.command.trim().is_empty() {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "command is empty"));
    }
    if !std::path::Path::new(&req.app_dir).is_dir() {
        return Err(AppError::new(StatusCode::BAD_REQUEST, format!("app_dir {} is not a directory", req.app_dir)));
    }
    if req.timeout_secs == 0 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "timeout_secs must be > 0"));
    }

    let mut watch = {
        let mut builds = st.builds.lock().await;
        match builds.get(&req.id) {
            Some(running) => {
                tracing::info!(id = %req.id, "build already running; waiting for it");
                running.clone()
            }
            None => {
                let index = reserve(&st, &req.id, None, &[]).await?;
                let (tx, rx) = tokio::sync::watch::channel(None);
                builds.insert(req.id.clone(), rx.clone());
                let st = st.clone();
                // Runs to the end even if the caller disconnects, then cleans up.
                tokio::spawn(async move {
                    let result = st.build(&req, index).await.map_err(|e| format!("{e:#}"));
                    st.release(&req.id, index, None).await;
                    st.builds.lock().await.remove(&req.id);
                    let _ = tx.send(Some(std::sync::Arc::new(result)));
                });
                rx
            }
        }
    };
    let done = watch
        .wait_for(Option::is_some)
        .await
        .map_err(|_| anyhow::anyhow!("the build task ended without a result"))?
        .clone()
        .expect("waited for Some");
    match done.as_ref() {
        Ok(result) => Ok(Json(result.clone())),
        Err(msg) => Err(anyhow::anyhow!("{msg}").into()),
    }
}

/// Deletes a build artifact that will not be booted.
async fn delete_build(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    check_id(&id)?;
    match tokio::fs::remove_file(st.artifact_path(&id)).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::new(StatusCode::NOT_FOUND, format!("build artifact {id} not found")))
        }
        Err(e) => Err(e.into()),
    }
}

/// One health probe, made from the host: what users of the app would see.
async fn vm_ready(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<ReadyResponse>> {
    let (info, exited, console) = {
        let mut inner = st.inner.lock().await;
        if let Some(d) = inner.down.get(&id) {
            let exited = d.info.state == "exited";
            let detail = match &d.last_error {
                Some(e) if exited => format!("the VM could not be booted again ({e})"),
                Some(e) => format!("the VM is down and will be booted again ({e})"),
                None => "the VM is being booted again".into(),
            };
            return Ok(Json(ReadyResponse { id, ready: false, exited, app_restarts: None, out_of_memory: false, detail }));
        }
        if inner.parked.contains_key(&id) {
            let detail = "the VM is stopped".into();
            return Ok(Json(ReadyResponse { id, ready: false, exited: false, app_restarts: None, out_of_memory: false, detail }));
        }
        let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
        let exited = entry.vm.has_exited();
        if exited {
            entry.info.state = "exited".into();
        }
        (entry.info.clone(), exited, entry.vm.console_log())
    };
    let mut resp = ReadyResponse { id, ready: false, exited, app_restarts: None, out_of_memory: false, detail: String::new() };
    if exited {
        if info.durable {
            // The supervisor boots it again; not a final state.
            resp.exited = false;
            resp.detail = "the VM stopped; the host agent boots it again".into();
        } else {
            resp.detail = "the VM has exited".into();
        }
        return Ok(Json(resp));
    }

    let guest = state::guest_health(&info.guest_ip).await;
    resp.app_restarts = guest.and_then(|g| g.app_restarts);
    resp.out_of_memory = guest.is_some_and(|g| g.oom_kills > 0)
        // Node gives up by itself, before the kernel has to kill it.
        || (resp.app_restarts.is_some_and(|n| n > 0) && state::node_heap_exhausted(&console).await);
    match (info.kind, info.port) {
        (WorkloadKind::Service, Some(port)) => match state::tcp_open(&info.guest_ip, port).await {
            Ok(()) => {
                // The port opens before the start script has created the database and user.
                let marker = state::guest_get(&info.guest_ip, &format!("/ready?check=file:{SERVICE_READY_FILE}")).await;
                match marker {
                    Some(v) if v["ready"] == true => {
                        resp.ready = true;
                        resp.detail = format!("port {port} accepts connections; the service is ready");
                    }
                    Some(_) => resp.detail = format!("port {port} is open; the service is still starting"),
                    // No guest agent in this VM: the open port is all we can check.
                    None => {
                        resp.ready = true;
                        resp.detail = format!("port {port} accepts connections (no guest agent to ask)");
                    }
                }
            }
            Err(e) => resp.detail = format!("nothing answers on {}:{port} yet ({e})", info.guest_ip),
        },
        (WorkloadKind::Web, Some(port)) => match state::tcp_open(&info.guest_ip, port).await {
            Ok(()) => {
                resp.ready = true;
                resp.detail = format!("port {port} accepts connections");
            }
            Err(e) => {
                // Ask inside the VM: a listener on 127.0.0.1 only is a common mistake.
                let inside = state::guest_get(&info.guest_ip, &format!("/ready?check=tcp:{port}")).await;
                resp.detail = if inside.is_some_and(|v| v["ready"] == true) {
                    format!(
                        "the app listens on port {port} inside the VM but not on {}; bind it to 0.0.0.0",
                        info.guest_ip
                    )
                } else {
                    format!("nothing answers on {}:{port} yet ({e})", info.guest_ip)
                };
            }
        },
        _ => match guest {
            Some(g) => {
                resp.ready = g.app_active;
                resp.detail = if g.app_active { "ca-app is active" } else { "ca-app is not active" }.into();
            }
            None => {
                resp.detail = format!(
                    "the guest agent does not answer on {}:{} (workers need the guest agent: set CA_GUEST_AGENT_BIN)",
                    info.guest_ip,
                    state::GUEST_AGENT_PORT
                );
            }
        },
    }
    Ok(Json(resp))
}

async fn get_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<VmInfo>> {
    let mut inner = st.inner.lock().await;
    if let Some(d) = inner.down.get(&id) {
        return Ok(Json(d.info.clone()));
    }
    if let Some(p) = inner.parked.get(&id) {
        return Ok(Json(p.info.clone()));
    }
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    if entry.vm.has_exited() {
        entry.info.state = "exited".into();
    }
    Ok(Json(entry.info.clone()))
}

/// Stops and removes a VM. A durable VM shuts down cleanly first and is not booted again;
/// its volumes are kept.
async fn delete_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    match st.remove_vm(&id).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(true) => Err(not_found(&id)),
        Err(false) => Err(AppError::new(StatusCode::CONFLICT, format!("VM {id} is booting; try again when it is up"))),
    }
}

/// The kill switch. The control plane marks the databases as stopped first; called directly,
/// its reconcile would create them again.
async fn stop_all(State(st): State<AppState>) -> ApiResult<Json<StopAllResult>> {
    // In its own task: it goes on if the caller disconnects.
    let task = tokio::spawn(async move { st.stop_all().await });
    Ok(Json(task.await.map_err(|e| anyhow::anyhow!("stopping all VMs failed: {e}"))?))
}

/// The console of a running VM, or of a VM's last boot while it is down.
async fn vm_logs(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<LogsResponse>> {
    let path = {
        let inner = st.inner.lock().await;
        match (inner.vms.get(&id), inner.down.get(&id)) {
            (Some(e), _) => e.vm.console_log(),
            (None, Some(d)) => std::path::PathBuf::from(&d.info.work_dir).join("console.log"),
            (None, None) => match inner.parked.get(&id) {
                Some(p) => std::path::PathBuf::from(&p.info.work_dir).join("console.log"),
                None => return Err(not_found(&id)),
            },
        }
    };
    let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    let lines = all[all.len().saturating_sub(200)..]
        .iter()
        .map(|l| l.to_string())
        .collect();
    Ok(Json(LogsResponse { id, lines }))
}

/// Runs to its end even if the caller disconnects: a VM must not stay paused or stopped.
async fn to_the_end<T: Send + 'static>(
    op: impl std::future::Future<Output = Result<T, OpError>> + Send + 'static,
) -> ApiResult<T> {
    let result = tokio::spawn(op).await.map_err(|e| anyhow::anyhow!("the operation failed: {e}"))?;
    result.map_err(|e| match e {
        OpError::NotFound(msg) => AppError::new(StatusCode::NOT_FOUND, msg),
        OpError::Conflict(msg) => AppError::new(StatusCode::CONFLICT, msg),
        OpError::Failed(e) => e.into(),
    })
}

/// Stops an app VM cleanly but keeps its disk and IP; its volumes become free.
async fn stop_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<VmInfo>> {
    Ok(Json(to_the_end(async move { st.stop_vm(&id).await }).await?))
}

/// Boots a stopped VM again, as it was.
async fn start_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<VmInfo>> {
    Ok(Json(to_the_end(async move { st.start_vm(&id).await }).await?))
}

async fn pause_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let mut inner = st.inner.lock().await;
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    entry.vm.pause().await?;
    entry.info.state = "paused".into();
    st.save(&entry.info, &entry.req).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let mut inner = st.inner.lock().await;
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    entry.vm.resume().await?;
    entry.info.state = "running".into();
    st.save(&entry.info, &entry.req).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn snapshot_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<SnapshotInfo>> {
    let inner = st.inner.lock().await;
    let entry = inner.vms.get(&id).ok_or_else(|| not_found(&id))?;
    let (snapshot, mem) = entry.vm.snapshot().await?;
    Ok(Json(SnapshotInfo {
        snapshot_path: snapshot.to_string_lossy().into_owned(),
        mem_file_path: mem.to_string_lossy().into_owned(),
    }))
}

// ---------------------------------------------------------------- volumes

async fn volume_with_owner(st: &AppState, mut v: VolumeInfo) -> VolumeInfo {
    v.attached_to = st.inner.lock().await.volumes_in_use.get(&v.id).cloned();
    v
}

async fn list_volumes(State(st): State<AppState>) -> ApiResult<Json<Vec<VolumeInfo>>> {
    let mut out = Vec::new();
    for v in st.volumes.list().await? {
        out.push(volume_with_owner(&st, v).await);
    }
    Ok(Json(out))
}

/// 201 with the new volume, or 200 with the existing one (its size is not changed).
async fn create_volume(
    State(st): State<AppState>,
    Json(req): Json<VolumeRequest>,
) -> ApiResult<(StatusCode, Json<VolumeInfo>)> {
    check_id(&req.id)?;
    if !(crate::volumes::MIN_MIB..=crate::volumes::MAX_MIB).contains(&req.size_mib) {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "size_mib must be between 64 and 1048576"));
    }
    let (v, created) = st.volumes.create(&req.id, req.size_mib).await?;
    let status = if created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(volume_with_owner(&st, v).await)))
}

async fn get_volume(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<VolumeInfo>> {
    check_id(&id)?;
    let v = st
        .volumes
        .get(&id)
        .await?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, format!("volume {id} not found")))?;
    Ok(Json(volume_with_owner(&st, v).await))
}

/// Deletes a volume and its data. Refused while a VM uses it.
async fn delete_volume(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    check_id(&id)?;
    // Hold the lock while deleting, so no VM can attach it in between.
    let inner = st.inner.lock().await;
    if let Some(owner) = inner.volumes_in_use.get(&id) {
        return Err(AppError::new(StatusCode::CONFLICT, format!("volume {id} is attached to VM {owner}; delete the VM first")));
    }
    let existed = st.volumes.delete(&id).await?;
    drop(inner);
    if existed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::new(StatusCode::NOT_FOUND, format!("volume {id} not found")))
    }
}

/// Grows a volume (never shrinks). A VM that uses it is stopped meanwhile.
async fn resize_volume(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ResizeVolumeRequest>,
) -> ApiResult<Json<VolumeInfo>> {
    check_id(&id)?;
    if req.size_mib > crate::volumes::MAX_MIB {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "size_mib must be at most 1048576"));
    }
    let resized = {
        let st = st.clone();
        to_the_end(async move { st.resize_volume(&id, req.size_mib).await }).await?
    };
    Ok(Json(volume_with_owner(&st, resized).await))
}

// ---------------------------------------------------------------- backups

/// `<volume>-<unix millis>`
fn check_backup_id(id: &str) -> ApiResult<()> {
    match id.rsplit_once('-') {
        Some((volume, at)) if !at.is_empty() && at.len() <= 20 && at.bytes().all(|b| b.is_ascii_digit()) => check_id(volume),
        _ => Err(AppError::new(StatusCode::BAD_REQUEST, format!("invalid backup id {id:?}"))),
    }
}

async fn list_backups(State(st): State<AppState>) -> ApiResult<Json<Vec<BackupInfo>>> {
    Ok(Json(st.backups.list().await?))
}

async fn create_backup(
    State(st): State<AppState>,
    Json(req): Json<CreateBackupRequest>,
) -> ApiResult<(StatusCode, Json<BackupInfo>)> {
    check_id(&req.volume)?;
    check_id(&req.reason)?;
    let b = to_the_end(async move { st.backup(&req.volume, &req.reason).await }).await?;
    Ok((StatusCode::CREATED, Json(b)))
}

async fn delete_backup(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    check_backup_id(&id)?;
    if st.backups.delete(&id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::new(StatusCode::NOT_FOUND, format!("backup {id} not found")))
    }
}

async fn restore_backup(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<RestoreResult>> {
    check_backup_id(&id)?;
    Ok(Json(to_the_end(async move { st.restore(&id).await }).await?))
}

fn not_found(id: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("VM {id} not found"))
}
