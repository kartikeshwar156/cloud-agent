use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use proto::{BuildRequest, BuildResult, CreateVmRequest, LogsResponse, ReadyResponse, SnapshotInfo, VmInfo, WorkloadKind};
use serde_json::{json, Value};

use crate::error::{self, ApiResult, AppError};
use crate::state::{self, AppState};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/vms", get(list_vms).post(create_vm))
        .route("/vms/{id}", get(get_vm).delete(delete_vm))
        .route("/vms/{id}/logs", get(vm_logs))
        .route("/vms/{id}/ready", get(vm_ready))
        .route("/builds", post(run_build))
        .route("/builds/{id}", delete(delete_build))
        .route("/vms/{id}/pause", post(pause_vm))
        .route("/vms/{id}/resume", post(resume_vm))
        .route("/vms/{id}/snapshot", post(snapshot_vm))
        .with_state(state)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    let vms = st.inner.lock().await.vms.len();
    Json(json!({ "ok": true, "vms": vms, "images": st.images() }))
}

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

async fn reserve(st: &AppState, id: &str) -> ApiResult<u8> {
    st.reserve(id).await.map_err(|e| match e {
        Some(msg) => AppError::new(StatusCode::CONFLICT, msg),
        None => AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no free network slots"),
    })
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

    let index = reserve(&st, &req.id).await?;
    // In its own task: if the caller disconnects, the boot still finishes and the network
    // slot is released or handed to the VM, never leaked.
    let task = tokio::spawn(async move {
        match st.boot(&req, index).await {
            Ok(entry) => {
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
                let index = reserve(&st, &req.id).await?;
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
    let (info, exited) = {
        let mut inner = st.inner.lock().await;
        let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
        let exited = entry.vm.has_exited();
        if exited {
            entry.info.state = "exited".into();
        }
        (entry.info.clone(), exited)
    };
    let mut resp = ReadyResponse { id, ready: false, exited, app_restarts: None, detail: String::new() };
    if exited {
        resp.detail = "the VM has exited".into();
        return Ok(Json(resp));
    }

    let guest = state::guest_health(&info.guest_ip).await;
    resp.app_restarts = guest.and_then(|g| g.app_restarts);
    match (info.kind, info.port) {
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
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    if entry.vm.has_exited() {
        entry.info.state = "exited".into();
    }
    Ok(Json(entry.info.clone()))
}

async fn delete_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let entry = {
        let mut inner = st.inner.lock().await;
        let entry = inner.vms.remove(&id).ok_or_else(|| not_found(&id))?;
        inner.used_indexes.remove(&entry.info.index);
        entry
    };
    st.destroy(entry).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn vm_logs(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<LogsResponse>> {
    let path = {
        let inner = st.inner.lock().await;
        inner.vms.get(&id).ok_or_else(|| not_found(&id))?.vm.console_log()
    };
    let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    let lines = all[all.len().saturating_sub(200)..]
        .iter()
        .map(|l| l.to_string())
        .collect();
    Ok(Json(LogsResponse { id, lines }))
}

async fn pause_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let mut inner = st.inner.lock().await;
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    entry.vm.pause().await?;
    entry.info.state = "paused".into();
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_vm(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let mut inner = st.inner.lock().await;
    let entry = inner.vms.get_mut(&id).ok_or_else(|| not_found(&id))?;
    entry.vm.resume().await?;
    entry.info.state = "running".into();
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

fn not_found(id: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("VM {id} not found"))
}
