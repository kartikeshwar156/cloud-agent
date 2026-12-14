use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{middleware, Json, Router};
use proto::{
    CreateProjectRequest, CreateVmRequest, DeployRequest, Deployment, LogsResponse, Project, VmInfo,
};
use serde_json::{json, Value};
use services::Provisioned;

use crate::error::{ApiResult, AppError};
use crate::{auth, AppState};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{name}", get(get_project).delete(delete_project))
        .route("/projects/{name}/analyze", post(reanalyze))
        .route("/projects/{name}/deploy", post(deploy).delete(stop))
        .route("/projects/{name}/logs", get(logs))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_token))
        .route("/health", get(|| async { Json(json!({ "ok": true })) }))
        .with_state(state)
}

async fn list_projects(State(st): State<AppState>) -> Json<Vec<Project>> {
    let projects = st.projects.lock().await;
    let mut out: Vec<Project> = projects.values().cloned().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Json(out)
}

async fn create_project(
    State(st): State<AppState>,
    Json(req): Json<CreateProjectRequest>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let valid_name = !req.name.is_empty()
        && req.name.len() <= 32
        && req.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid_name {
        return Err(bad_request("name must be 1-32 chars of a-z, 0-9 and '-'"));
    }
    let path = FsPath::new(&req.path);
    if !path.is_absolute() || !path.is_dir() {
        return Err(bad_request("path must be an absolute path to an existing directory"));
    }
    let manifest = analyzer::analyze(path)?;

    let mut projects = st.projects.lock().await;
    if projects.contains_key(&req.name) {
        return Err(AppError::new(StatusCode::CONFLICT, format!("project {} exists", req.name)));
    }
    let project = Project {
        name: req.name.clone(),
        path: req.path,
        manifest,
        deployment: None,
    };
    projects.insert(req.name, project.clone());
    Ok((StatusCode::CREATED, Json(project)))
}

async fn get_project(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Project>> {
    let projects = st.projects.lock().await;
    projects.get(&name).cloned().map(Json).ok_or_else(|| not_found(&name))
}

async fn reanalyze(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Project>> {
    let mut projects = st.projects.lock().await;
    let project = projects.get_mut(&name).ok_or_else(|| not_found(&name))?;
    project.manifest = analyzer::analyze(FsPath::new(&project.path))?;
    Ok(Json(project.clone()))
}

async fn delete_project(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    stop_vm(&st, &name).await?;
    st.projects.lock().await.remove(&name);
    Ok(StatusCode::NO_CONTENT)
}

/// Analyze -> provision services -> pick host -> replace the old VM with a new one.
async fn deploy(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<DeployRequest>,
) -> ApiResult<Json<Deployment>> {
    let path = {
        let projects = st.projects.lock().await;
        projects.get(&name).ok_or_else(|| not_found(&name))?.path.clone()
    };

    let manifest = analyzer::analyze(FsPath::new(&path))?;
    let start_command = req
        .start_command
        .clone()
        .or_else(|| manifest.start_command.clone())
        .ok_or_else(|| bad_request("no start command detected; pass start_command"))?;
    let port = req.port.unwrap_or(manifest.port);

    let mut env = BTreeMap::new();
    let mut statuses = Vec::new();
    for service in &manifest.services {
        let provisioned = services::provision(service.kind, &name, &st.cfg.services).await;
        if let Provisioned::Ready { env: service_env, .. } = &provisioned {
            env.extend(service_env.clone());
        }
        statuses.push(provisioned.status());
    }

    let host = st
        .scheduler
        .lock()
        .await
        .pick()
        .cloned()
        .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no host has free capacity"))?;

    // Simple replace. Next step: boot the new VM, health-check it, switch the edge route,
    // then stop the old one (zero-downtime deploys).
    stop_vm(&st, &name).await?;

    let now = unix_now();
    let vm_req = CreateVmRequest {
        id: format!("{name}-{now}"),
        vcpus: req.vcpus.unwrap_or(1),
        mem_mib: req.mem_mib.unwrap_or(512),
        app_dir: Some(path),
        start_command: Some(start_command),
        port: Some(port),
        env,
    };
    let resp = st
        .http
        .post(format!("{}/vms", host.agent_url))
        .json(&vm_req)
        .send()
        .await
        .context("calling the host agent")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("host agent returned {status}: {body}"),
        ));
    }
    let vm: VmInfo = resp.json().await?;
    st.scheduler.lock().await.record_start(&host.name);

    // TODO edge: register `{name}.{apps_domain}` -> `{guest_ip}:{port}` with Caddy's admin API.
    let deployment = Deployment {
        internal_url: format!("http://{}:{port}", vm.guest_ip),
        public_url: st.cfg.apps_domain.as_ref().map(|d| format!("https://{name}.{d}")),
        services: statuses,
        created_at_unix: now,
        vm,
    };

    let mut projects = st.projects.lock().await;
    if let Some(project) = projects.get_mut(&name) {
        project.manifest = manifest;
        project.deployment = Some(deployment.clone());
    }
    Ok(Json(deployment))
}

async fn stop(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    if !st.projects.lock().await.contains_key(&name) {
        return Err(not_found(&name));
    }
    stop_vm(&st, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn logs(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<LogsResponse>> {
    let vm_id = current_vm(&st, &name)
        .await?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, format!("{name} is not deployed")))?;
    let url = format!("{}/vms/{vm_id}/logs", st.cfg.hostagent_url);
    let resp: LogsResponse = st.http.get(url).send().await?.error_for_status()?.json().await?;
    Ok(Json(resp))
}

async fn stop_vm(st: &AppState, name: &str) -> ApiResult<()> {
    let Some(vm_id) = current_vm(st, name).await? else {
        return Ok(());
    };
    let url = format!("{}/vms/{vm_id}", st.cfg.hostagent_url);
    let resp = st.http.delete(url).send().await?;
    if !resp.status().is_success() && resp.status() != StatusCode::NOT_FOUND {
        let body: Value = resp.json().await.unwrap_or_default();
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("stopping {vm_id}: {body}")));
    }
    st.scheduler.lock().await.record_stop("local");
    if let Some(project) = st.projects.lock().await.get_mut(name) {
        project.deployment = None;
    }
    Ok(())
}

async fn current_vm(st: &AppState, name: &str) -> ApiResult<Option<String>> {
    let projects = st.projects.lock().await;
    let project = projects.get(name).ok_or_else(|| not_found(name))?;
    Ok(project.deployment.as_ref().map(|d| d.vm.id.clone()))
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn not_found(name: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("project {name} not found"))
}

fn bad_request(msg: &str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, msg)
}
