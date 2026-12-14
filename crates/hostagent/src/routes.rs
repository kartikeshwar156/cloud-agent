use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use proto::{CreateVmRequest, LogsResponse, SnapshotInfo, VmInfo};
use serde_json::{json, Value};

use crate::error::{ApiResult, AppError};
use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/vms", get(list_vms).post(create_vm))
        .route("/vms/{id}", get(get_vm).delete(delete_vm))
        .route("/vms/{id}/logs", get(vm_logs))
        .route("/vms/{id}/pause", post(pause_vm))
        .route("/vms/{id}/resume", post(resume_vm))
        .route("/vms/{id}/snapshot", post(snapshot_vm))
        .with_state(state)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    let inner = st.inner.lock().await;
    Json(json!({ "ok": true, "vms": inner.vms.len() }))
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

async fn create_vm(
    State(st): State<AppState>,
    Json(req): Json<CreateVmRequest>,
) -> ApiResult<(StatusCode, Json<VmInfo>)> {
    let valid_id = !req.id.is_empty()
        && req.id.len() <= 48
        && req.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid_id {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "id must be 1-48 chars of a-z, 0-9 and '-'",
        ));
    }
    if req.vcpus == 0 || req.mem_mib < 128 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "need vcpus >= 1 and mem_mib >= 128"));
    }

    let index = {
        let mut inner = st.inner.lock().await;
        if inner.vms.contains_key(&req.id) || inner.booting.contains(&req.id) {
            return Err(AppError::new(StatusCode::CONFLICT, format!("VM {} already exists", req.id)));
        }
        let Some(index) = (1..=254u8).find(|i| !inner.used_indexes.contains(i)) else {
            return Err(AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no free network slots"));
        };
        inner.used_indexes.insert(index);
        inner.booting.insert(req.id.clone());
        index
    };

    let result = st.boot(&req, index).await;

    let mut inner = st.inner.lock().await;
    inner.booting.remove(&req.id);
    match result {
        Ok(entry) => {
            let info = entry.info.clone();
            inner.vms.insert(req.id.clone(), entry);
            Ok((StatusCode::CREATED, Json(info)))
        }
        Err(e) => {
            inner.used_indexes.remove(&index);
            drop(inner);
            let tap = network::TapConfig::for_index(index).tap_name;
            let _ = network::delete_tap(&tap).await;
            Err(e.into())
        }
    }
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
