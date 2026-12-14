use std::path::Path as FsPath;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{middleware, Json, Router};
use proto::{CreateProjectRequest, DeployRequest, Deployment, DeploymentStatus, LogsResponse, Project};
use serde::Deserialize;
use serde_json::json;

use crate::error::{ApiResult, AppError};
use crate::reconcile::Report;
use crate::{auth, db, deploy, hostagent, jobs, reconcile, AppState};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{name}", get(get_project).delete(delete_project))
        .route("/projects/{name}/analyze", post(reanalyze))
        .route("/projects/{name}/deploy", post(deploy).delete(stop))
        .route("/projects/{name}/deployments", get(list_deployments))
        .route("/projects/{name}/deployments/{id}", get(get_deployment))
        .route("/projects/{name}/logs", get(logs))
        .route("/admin/reconcile", post(reconcile_now))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_token))
        .route("/health", get(|| async { Json(json!({ "ok": true })) }))
        .with_state(state)
}

async fn list_projects(State(st): State<AppState>) -> ApiResult<Json<Vec<Project>>> {
    Ok(Json(db::list_projects(&st.db).await?))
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
    if !db::insert_project(&st.db, &req.name, &req.path, &manifest).await? {
        return Err(AppError::new(StatusCode::CONFLICT, format!("project {} exists", req.name)));
    }
    let project = db::get_project(&st.db, &req.name).await?.ok_or_else(|| not_found(&req.name))?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn get_project(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Project>> {
    Ok(Json(project(&st, &name).await?))
}

async fn reanalyze(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Project>> {
    let mut project = project(&st, &name).await?;
    project.manifest = analyzer::analyze(FsPath::new(&project.path))?;
    db::update_manifest(&st.db, &name, &project.manifest).await?;
    Ok(Json(project))
}

async fn delete_project(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    project(&st, &name).await?;
    if jobs::has_running(&st.db, &name).await? {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            format!("a deploy of {name} is in progress; try again when it finishes"),
        ));
    }
    jobs::cancel_queued(&st.db, &name).await?;
    deploy::stop_current(&st, &name).await?;
    // Failed deployments keep their VM for logs; remove those too before the rows go away.
    for d in db::list_deployments(&st.db, &name, 1000).await? {
        if let Some(vm) = &d.vm {
            let agent_url = deploy::agent_url_for(&st, d.host.as_deref()).await;
            hostagent::delete_vm(&st.http, &agent_url, &vm.id).await?;
        }
    }
    db::delete_project(&st.db, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Queues a deploy and returns at once with the `queued` deployment. Poll
/// `GET /projects/{name}/deployments/{id}` until its status is settled.
async fn deploy(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<DeployRequest>,
) -> ApiResult<(StatusCode, Json<Deployment>)> {
    let project = project(&st, &name).await?;
    if req.start_command.is_none() && project.manifest.start_command.is_none() {
        return Err(bad_request("no start command detected; pass start_command"));
    }
    if req.vcpus == Some(0) || req.mem_mib.is_some_and(|m| m < 128) {
        return Err(bad_request("need vcpus >= 1 and mem_mib >= 128"));
    }
    // Also the VM id: name (<= 32) + '-' + 13-digit millis stays within the host agent's 48.
    let id = format!("{name}-{}", unix_millis());
    let deployment = jobs::enqueue_deploy(&st.db, &name, &id, &req).await?;
    st.jobs_notify.notify_one();
    Ok((StatusCode::ACCEPTED, Json(deployment)))
}

async fn stop(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<StatusCode> {
    project(&st, &name).await?;
    jobs::cancel_queued(&st.db, &name).await?;
    deploy::stop_current(&st, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ListQuery {
    limit: Option<i64>,
}

async fn list_deployments(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<Deployment>>> {
    project(&st, &name).await?;
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    Ok(Json(db::list_deployments(&st.db, &name, limit).await?))
}

async fn get_deployment(
    State(st): State<AppState>,
    Path((name, id)): Path<(String, String)>,
) -> ApiResult<Json<Deployment>> {
    match db::get_deployment(&st.db, &id).await? {
        Some(d) if d.project == name => Ok(Json(d.into_deployment())),
        _ => Err(AppError::new(StatusCode::NOT_FOUND, format!("deployment {id} of {name} not found"))),
    }
}

/// Console of the newest deployment that has a VM: the running one, or the last failed one.
async fn logs(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<LogsResponse>> {
    project(&st, &name).await?;
    let d = db::latest_deployment_with_vm(&st.db, &name)
        .await?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, format!("{name} has never booted a VM")))?;
    if matches!(d.status(), DeploymentStatus::Stopped | DeploymentStatus::Cancelled) {
        return Err(AppError::new(StatusCode::NOT_FOUND, format!("{name} is stopped; its VM is gone")));
    }
    let agent_url = deploy::agent_url_for(&st, d.host.as_deref()).await;
    let vm_id = d.vm.as_ref().map(|v| v.0.id.clone()).unwrap_or(d.id);
    Ok(Json(hostagent::logs(&st.http, &agent_url, &vm_id).await?))
}

async fn reconcile_now(State(st): State<AppState>) -> ApiResult<Json<Report>> {
    Ok(Json(reconcile::run_once(&st).await?))
}

async fn project(st: &AppState, name: &str) -> ApiResult<Project> {
    db::get_project(&st.db, name).await?.ok_or_else(|| not_found(name))
}

fn unix_millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn not_found(name: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("project {name} not found"))
}

fn bad_request(msg: &str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, msg)
}
