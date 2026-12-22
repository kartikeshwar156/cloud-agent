use std::path::Path as FsPath;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{middleware, Json, Router};
use proto::{
    error_code, AddServiceRequest, AppVolumeInfo, AppVolumeRequest, CreateProjectRequest, DeployRequest, Deployment,
    DeploymentLogs, DeploymentStatus, LogKind, LogsResponse, Project, ProjectBackup, ProjectBackupRequest,
    ResizeRequest, RestoreResult, ServiceInfo, ServiceKind, StorageInfo, StorageRequest, WorkloadKind,
};
use serde::Deserialize;
use serde_json::json;

use crate::error::{ApiResult, AppError};
use crate::reconcile::Report;
use crate::{appvolume, auth, backups, db, dbvm, deploy, hostagent, jobs, reconcile, stop_all, storage, AppState};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{name}", get(get_project).delete(delete_project))
        .route("/projects/{name}/analyze", post(reanalyze))
        .route("/projects/{name}/deploy", post(deploy).delete(stop))
        .route("/projects/{name}/deployments", get(list_deployments))
        .route("/projects/{name}/deployments/{id}", get(get_deployment))
        .route("/projects/{name}/logs", get(logs))
        .route("/projects/{name}/services", get(list_services).post(add_service))
        .route("/projects/{name}/services/{kind}", get(get_service).delete(remove_service))
        .route("/projects/{name}/services/{kind}/logs", get(service_logs))
        .route("/projects/{name}/services/{kind}/resize", post(resize_service))
        .route("/projects/{name}/volume", get(get_volume).put(put_volume).delete(remove_volume))
        .route("/projects/{name}/volume/resize", post(resize_volume))
        .route("/projects/{name}/storage", get(get_storage).put(put_storage).delete(remove_storage))
        .route("/projects/{name}/backups", get(list_backups).post(create_backups))
        .route("/projects/{name}/backups/{id}", delete(delete_backup))
        .route("/projects/{name}/backups/{id}/restore", post(restore_backup))
        .route("/admin/reconcile", post(reconcile_now))
        .route("/admin/stop-all", post(stop_everything))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_token))
        .route("/health", get(|| async { Json(json!({ "ok": true })) }))
        .with_state(state)
}

/// The kill switch. Runs to its end even if the caller disconnects.
async fn stop_everything(State(st): State<AppState>) -> ApiResult<Json<stop_all::Report>> {
    let task = tokio::spawn(async move { stop_all::run(&st).await });
    Ok(Json(task.await.map_err(|e| anyhow::anyhow!("stopping all VMs failed: {e}"))??))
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

#[derive(Deserialize)]
struct DeleteQuery {
    /// Also delete the database volumes and passwords. Default false: the data is kept, and a
    /// project created again under the same name gets it back.
    #[serde(default)]
    delete_data: bool,
}

async fn delete_project(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    project(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    jobs::cancel_queued(&st.db, &name).await?;
    deploy::stop_current(&st, &name).await?;
    // Failed deployments keep their VM for logs; remove those too before the rows go away.
    for d in db::list_deployments(&st.db, &name, 1000).await? {
        if let Some(vm) = &d.vm {
            let agent_url = deploy::agent_url_for(&st, d.host.as_deref()).await;
            hostagent::delete_vm(&st.http, &agent_url, &vm.id).await?;
        }
    }
    for row in db::list_services(&st.db, &name).await? {
        dbvm::remove(&st, &row, q.delete_data).await?;
    }
    if q.delete_data {
        // Also data kept by an earlier removal, which no service row points to.
        for engine in &services::vm::ENGINES {
            dbvm::delete_kept_data(&st, &name, engine).await?;
        }
        storage::delete_kept_data(&st, &name).await?;
        appvolume::delete_data(&st, &name).await?;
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
        return Err(bad_request("no start command detected; pass start_command")
            .code(error_code::NO_START_COMMAND)
            .hint("deploy again with start_command, e.g. \"node server.js\" or \"python3 app.py\""));
    }
    let (max_mem, max_vcpus) = (st.cfg.max_app_mem_mib, st.cfg.max_app_vcpus);
    if req.mem_mib.is_some_and(|m| !(128..=max_mem).contains(&m)) {
        return Err(bad_request(&format!("memory must be 128 to {max_mem} MB")));
    }
    if req.vcpus.is_some_and(|c| !(1..=max_vcpus).contains(&c)) {
        return Err(bad_request(&format!("cpus must be 1 to {max_vcpus}")));
    }
    if req.kind == Some(WorkloadKind::Service) {
        return Err(bad_request("kind service is for the project's database VMs; deploy an app as web or worker"));
    }
    if req.kind == Some(WorkloadKind::Worker) && req.port.is_some() {
        return Err(bad_request("a worker has no port; drop port, or deploy with kind web"));
    }
    db::save_app_size(&st.db, &name, req.mem_mib, req.vcpus).await?;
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

#[derive(Deserialize)]
struct LogsQuery {
    /// runtime (default) | build | deploy
    kind: Option<String>,
    /// A deployment id; default: the newest deployment that has this kind of log.
    deployment: Option<String>,
    /// Most lines to return (default 200, at most 5000).
    lines: Option<i64>,
}

/// - `runtime`: the VM console, live while the VM exists; for a failed deployment whose VM is
///   gone, the lines kept when it failed.
/// - `build`: the build command's output.
/// - `deploy`: what the pipeline did, step by step.
async fn logs(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<LogsQuery>,
) -> ApiResult<Json<DeploymentLogs>> {
    project(&st, &name).await?;
    let kind = match q.kind.as_deref().unwrap_or("runtime") {
        "runtime" => LogKind::Runtime,
        "build" => LogKind::Build,
        "deploy" => LogKind::Deploy,
        other => return Err(bad_request(&format!("unknown log kind {other:?}; use runtime, build or deploy"))),
    };
    let limit = q.lines.unwrap_or(200).clamp(1, 5000);

    let d = match &q.deployment {
        Some(id) => match db::get_deployment(&st.db, id).await? {
            Some(d) if d.project == name => Some(d),
            _ => return Err(AppError::new(StatusCode::NOT_FOUND, format!("deployment {id} of {name} not found"))),
        },
        None => match kind {
            LogKind::Runtime => db::latest_deployment_with_vm(&st.db, &name).await?,
            LogKind::Build => match db::latest_with_logs(&st.db, &name, LogKind::Build).await? {
                Some(id) => db::get_deployment(&st.db, &id).await?,
                None => None,
            },
            LogKind::Deploy => db::latest_deployment(&st.db, &name).await?,
        },
    };
    let Some(d) = d else {
        let msg = match kind {
            LogKind::Runtime => format!("{name} has never booted a VM"),
            LogKind::Build => format!("{name} has no build logs (no deployment ran a build)"),
            LogKind::Deploy => format!("{name} has never been deployed"),
        };
        return Err(AppError::new(StatusCode::NOT_FOUND, msg));
    };

    let stopped = matches!(d.status(), DeploymentStatus::Stopped | DeploymentStatus::Cancelled);
    if kind == LogKind::Runtime && !stopped {
        if let Some(vm) = &d.vm {
            let agent_url = deploy::agent_url_for(&st, d.host.as_deref()).await;
            if let Ok(live) = hostagent::logs(&st.http, &agent_url, &vm.0.id).await {
                let lines = live.lines[live.lines.len().saturating_sub(limit as usize)..].to_vec();
                return Ok(Json(DeploymentLogs { id: d.id, kind, source: "live".into(), lines }));
            }
        }
    }
    let lines = db::read_logs(&st.db, &d.id, kind, limit).await?;
    if lines.is_empty() && kind == LogKind::Runtime {
        let msg = if stopped {
            format!("{name} is stopped; its VM is gone")
        } else {
            format!("the VM of {} is gone and no console was kept", d.id)
        };
        return Err(AppError::new(StatusCode::NOT_FOUND, msg));
    }
    Ok(Json(DeploymentLogs { id: d.id, kind, source: "stored".into(), lines }))
}

// ---------------------------------------------------------------- services

fn service_kind(kind: &str) -> ApiResult<ServiceKind> {
    db::parse_kind(kind).ok_or_else(|| {
        bad_request(&format!(
            "unknown service kind {kind:?}; use postgres, redis, mysql, mongo, object_storage, email or auth"
        ))
    })
}

async fn service_row(st: &AppState, name: &str, kind: ServiceKind) -> ApiResult<db::ServiceRow> {
    db::get_service(&st.db, name, kind).await?.ok_or_else(|| {
        AppError::new(StatusCode::NOT_FOUND, format!("{name} has no {} service", db::kind_str(kind)))
            .hint(format!("it is created on deploy when detected, or with POST /projects/{name}/services"))
    })
}

/// The project's services: database VMs with their address, state and env var names.
async fn list_services(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<ServiceInfo>>> {
    project(&st, &name).await?;
    let mut out = Vec::new();
    for row in db::list_services(&st.db, &name).await? {
        out.push(dbvm::info(&st, &row).await);
    }
    Ok(Json(out))
}

/// Provisions a service now (a database VM in `vm` mode) and keeps it in the project's
/// services even if the analyzer does not detect it. Waits until it is ready.
async fn add_service(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<AddServiceRequest>,
) -> ApiResult<(StatusCode, Json<ServiceInfo>)> {
    project(&st, &name).await?;
    let host = match dbvm::host_of(&st, &name).await? {
        Some(h) => st.scheduler.lock().await.get(&h).cloned(),
        None => st.scheduler.lock().await.pick().cloned(),
    }
    .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no host has free capacity").code(error_code::NO_CAPACITY))?;
    db::request_service(&st.db, &name, req.kind).await?;
    dbvm::provision(&st, &name, req.kind, &host, None).await?;
    let row = service_row(&st, &name, req.kind).await?;
    Ok((StatusCode::CREATED, Json(dbvm::info(&st, &row).await)))
}

async fn get_service(
    State(st): State<AppState>,
    Path((name, kind)): Path<(String, String)>,
) -> ApiResult<Json<ServiceInfo>> {
    project(&st, &name).await?;
    let row = service_row(&st, &name, service_kind(&kind)?).await?;
    Ok(Json(dbvm::info(&st, &row).await))
}

/// Removes the service's VM. Its data (volume) and password are kept unless `delete_data=true`;
/// a later deploy or `POST .../services` brings it back with the same data. With
/// `delete_data=true` it also deletes data kept by an earlier removal.
async fn remove_service(
    State(st): State<AppState>,
    Path((name, kind)): Path<(String, String)>,
    Query(q): Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    project(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    let kind = service_kind(&kind)?;
    if q.delete_data && db::get_service(&st.db, &name, kind).await?.is_none() {
        let deleted = match services::vm::engine(kind) {
            Some(engine) => dbvm::delete_kept_data(&st, &name, &engine).await?,
            None => kind == ServiceKind::ObjectStorage && storage::delete_kept_data(&st, &name).await?,
        };
        if deleted {
            return Ok(StatusCode::NO_CONTENT);
        }
    }
    let row = service_row(&st, &name, kind).await?;
    dbvm::remove(&st, &row, q.delete_data).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The database VM's console: its start script, the database's own log lines, systemd.
async fn service_logs(
    State(st): State<AppState>,
    Path((name, kind)): Path<(String, String)>,
    Query(q): Query<LogsQuery>,
) -> ApiResult<Json<LogsResponse>> {
    project(&st, &name).await?;
    let row = service_row(&st, &name, service_kind(&kind)?).await?;
    let Some(vm_id) = row.vm_id.clone() else {
        return Err(AppError::new(StatusCode::NOT_FOUND, format!("the {kind} service of {name} has no VM (mode {})", row.mode)));
    };
    let agent = deploy::agent_url_for(&st, row.host.as_deref()).await;
    let mut logs = hostagent::logs(&st.http, &agent, &vm_id).await?;
    let limit = q.lines.unwrap_or(200).clamp(1, 5000) as usize;
    logs.lines = logs.lines[logs.lines.len().saturating_sub(limit)..].to_vec();
    Ok(Json(logs))
}

/// Grows the database's volume; its VM restarts (a few seconds without the database).
async fn resize_service(
    State(st): State<AppState>,
    Path((name, kind)): Path<(String, String)>,
    Json(req): Json<ResizeRequest>,
) -> ApiResult<Json<ServiceInfo>> {
    project(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    let kind = service_kind(&kind)?;
    let row = service_row(&st, &name, kind).await?;
    if row.mode == storage::MODE {
        return Err(bad_request("a bucket has a size limit, not a volume of its own")
            .hint(format!("change it: ca storage {name} add --limit 5G")));
    }
    if row.volume.is_none() {
        return Err(bad_request(&format!("the {} service of {name} has no volume (mode {})", row.kind, row.mode)));
    }
    dbvm::resize(&st, &row, req.size_mib).await?;
    let row = service_row(&st, &name, kind).await?;
    Ok(Json(dbvm::info(&st, &row).await))
}

// ---------------------------------------------------------------- app volume

async fn volume_row(st: &AppState, name: &str) -> ApiResult<db::AppVolumeRow> {
    project(st, name).await?;
    db::get_app_volume(&st.db, name).await?.ok_or_else(|| {
        AppError::new(StatusCode::NOT_FOUND, format!("{name} has no volume"))
            .hint(format!("add one: ca volume {name} add /data --size 1G"))
    })
}

async fn get_volume(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<AppVolumeInfo>> {
    let row = volume_row(&st, &name).await?;
    Ok(Json(appvolume::info(&st, &row).await))
}

/// Adds the volume, or changes its mount point or size. The next deploy mounts it. Data kept by
/// an earlier removal is found again.
async fn put_volume(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<AppVolumeRequest>,
) -> ApiResult<Json<AppVolumeInfo>> {
    project(&st, &name).await?;
    let mount = appvolume::check_mount(&req.mount).map_err(|e| bad_request(&e))?;
    no_deploy_running(&st, &name).await?;
    let host = match dbvm::host_of(&st, &name).await? {
        Some(h) => st.scheduler.lock().await.get(&h).cloned(),
        None => st.scheduler.lock().await.pick().cloned(),
    }
    .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no host has free capacity").code(error_code::NO_CAPACITY))?;
    let row = appvolume::put(&st, &name, &mount, req.size_mib, &host).await?;
    Ok(Json(appvolume::info(&st, &row).await))
}

async fn resize_volume(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<ResizeRequest>,
) -> ApiResult<Json<AppVolumeInfo>> {
    let row = volume_row(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    appvolume::resize(&st, &row, req.size_mib).await?;
    Ok(Json(appvolume::info(&st, &volume_row(&st, &name).await?).await))
}

/// The app keeps it until the next deploy or stop. The data is kept unless `delete_data=true`,
/// which needs the app stopped.
async fn remove_volume(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    project(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    if q.delete_data {
        if let Some(vm) = appvolume::attached_to(&st, &name).await? {
            return Err(AppError::new(StatusCode::CONFLICT, format!("the volume is in use by the running app (VM {vm})"))
                .hint(format!("stop it first: ca stop {name}")));
        }
        if !appvolume::delete_data(&st, &name).await? {
            volume_row(&st, &name).await?; // 404 if there was nothing at all
        }
    } else {
        volume_row(&st, &name).await?;
    }
    db::delete_app_volume(&st.db, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- object storage

async fn bucket_row(st: &AppState, name: &str) -> ApiResult<db::ServiceRow> {
    project(st, name).await?;
    db::get_service(&st.db, name, ServiceKind::ObjectStorage).await?.filter(|r| r.mode == storage::MODE).ok_or_else(|| {
        AppError::new(StatusCode::NOT_FOUND, format!("{name} has no storage")).hint(format!("add it: ca storage {name} add"))
    })
}

async fn get_storage(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<StorageInfo>> {
    let row = bucket_row(&st, &name).await?;
    Ok(Json(storage::info(&st, &row).await?))
}

/// Adds a bucket, or changes the limit of the one it has. Waits until it is ready; the next
/// deploy gets its env vars. Files kept by an earlier removal are found again.
async fn put_storage(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<StorageRequest>,
) -> ApiResult<Json<StorageInfo>> {
    project(&st, &name).await?;
    if st.cfg.services.mode != services::ServicesMode::Vm {
        return Err(bad_request("object storage needs CA_SERVICES_MODE=vm (the default)"));
    }
    let max = st.cfg.storage.volume_mib;
    if req.limit_mib.is_some_and(|l| !(1..=max).contains(&l)) {
        return Err(bad_request(&format!("the limit must be 1 to {max} MB (the size of the storage disk)")));
    }
    no_deploy_running(&st, &name).await?;
    let host = match dbvm::host_of(&st, &name).await? {
        Some(h) => st.scheduler.lock().await.get(&h).cloned(),
        None => st.scheduler.lock().await.pick().cloned(),
    }
    .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, "no host has free capacity").code(error_code::NO_CAPACITY))?;
    // A detected bucket is not "requested" just because its limit changes.
    if db::get_service(&st.db, &name, ServiceKind::ObjectStorage).await?.is_none() {
        db::request_service(&st.db, &name, ServiceKind::ObjectStorage).await?;
    }
    storage::provision(&st, &name, &host, req.limit_mib, None).await?;
    Ok(Json(storage::info(&st, &bucket_row(&st, &name).await?).await?))
}

/// The app loses access at once. The files are kept unless `delete_data=true`.
async fn remove_storage(
    st: State<AppState>,
    Path(name): Path<String>,
    q: Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    remove_service(st, Path((name, "object_storage".into())), q).await
}

// ---------------------------------------------------------------- backups

async fn list_backups(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Vec<ProjectBackup>>> {
    let list = backups::list(&st, &name).await?;
    if list.is_empty() {
        project(&st, &name).await?; // a deleted project is only known by its backups
    }
    Ok(Json(list))
}

/// Backs up now and waits: one source, or all of the project's databases and its volume.
async fn create_backups(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<ProjectBackupRequest>,
) -> ApiResult<(StatusCode, Json<Vec<ProjectBackup>>)> {
    project(&st, &name).await?;
    no_deploy_running(&st, &name).await?;
    let source = req.source.as_deref().map(backup_source).transpose()?;
    let mut sources = backups::sources(&st, &name).await?;
    if let Some(wanted) = &source {
        sources.retain(|s| s.source == *wanted);
    }
    if sources.is_empty() {
        let what = source.unwrap_or_else(|| "database and no volume".into());
        return Err(AppError::new(StatusCode::NOT_FOUND, format!("{name} has no {what} to back up")));
    }
    let mut out = Vec::new();
    for s in &sources {
        out.push(backups::create(&st, s, "manual").await?);
    }
    Ok((StatusCode::CREATED, Json(out)))
}

/// `valkey` -> `redis`, as in the service routes; `volume` stays.
fn backup_source(s: &str) -> ApiResult<String> {
    if s == backups::VOLUME {
        return Ok(s.into());
    }
    let kind = db::parse_kind(s).filter(|k| services::vm::engine(*k).is_some());
    kind.map(db::kind_str)
        .ok_or_else(|| bad_request(&format!("unknown backup source {s:?}; use postgres, redis, mysql, mongo or volume")))
}

async fn find_backup(st: &AppState, name: &str, id: &str) -> ApiResult<ProjectBackup> {
    backups::list(st, name).await?.into_iter().find(|b| b.backup.id == id).ok_or_else(|| {
        AppError::new(StatusCode::NOT_FOUND, format!("{name} has no backup {id}")).hint(format!("list them: ca backups {name}"))
    })
}

async fn delete_backup(
    State(st): State<AppState>,
    Path((name, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let b = find_backup(&st, &name, &id).await?;
    let agent = deploy::agent_url_for(&st, Some(&b.host)).await;
    hostagent::delete_backup(&st.http, &agent, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Replaces the data with the backup's; the current data is backed up first. The VM that uses it
/// restarts. Waits until a database is ready again.
async fn restore_backup(
    State(st): State<AppState>,
    Path((name, id)): Path<(String, String)>,
) -> ApiResult<Json<RestoreResult>> {
    let b = find_backup(&st, &name, &id).await?;
    no_deploy_running(&st, &name).await?;
    Ok(Json(backups::restore(&st, &name, &b).await?))
}

async fn reconcile_now(State(st): State<AppState>) -> ApiResult<Json<Report>> {
    Ok(Json(reconcile::run_once(&st).await?))
}

/// 409 while a deploy runs. One that is already settled (`running`, `failed`) may still be
/// removing the previous VM: that takes seconds, so wait for it.
async fn no_deploy_running(st: &AppState, name: &str) -> ApiResult<()> {
    for _ in 0..300 {
        if !jobs::has_running(&st.db, name).await? {
            return Ok(());
        }
        if db::latest_deployment(&st.db, name).await?.is_some_and(|d| d.status().in_progress()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(AppError::new(StatusCode::CONFLICT, format!("a deploy of {name} is in progress; try again when it finishes")))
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
    // Code `invalid_request`: the caller must change the request.
    AppError::new(StatusCode::BAD_REQUEST, msg)
}
