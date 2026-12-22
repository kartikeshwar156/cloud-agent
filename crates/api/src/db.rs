//! All SQL for control-plane state. Queries are checked at runtime (no DB needed to compile).

use std::collections::HashMap;

use anyhow::{Context, Result};
use proto::{
    BuildSummary, DeployRequest, Deployment, DeploymentStatus, LogKind, Manifest, Project, ServiceKind, ServiceStatus,
    VmInfo, WorkloadKind,
};
use sqlx::postgres::PgPoolOptions;
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};

pub async fn connect(url: &str) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(url)
        .await
        .context("connecting to the control-plane database (CA_DATABASE_URL)")?;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("running database migrations")?;
    Ok(pool)
}

// ---------------------------------------------------------------- rows

#[derive(FromRow)]
struct ProjectRow {
    name: String,
    source: String,
    manifest: Json<Manifest>,
    current_deployment: Option<String>,
}

const DEPLOYMENT_COLUMNS: &str = "id, project, kind, status, request, host, vm, internal_url, public_url, \
     services, error, error_code, warning, mem_mib, vcpus, build, extract(epoch from created_at)::bigint AS created_at_unix, \
     extract(epoch from updated_at)::bigint AS updated_at_unix";

#[derive(FromRow)]
pub struct DeploymentRow {
    pub id: String,
    pub project: String,
    pub kind: String,
    pub status: String,
    pub request: Json<DeployRequest>,
    pub host: Option<String>,
    pub vm: Option<Json<VmInfo>>,
    pub internal_url: Option<String>,
    pub public_url: Option<String>,
    pub services: Json<Vec<ServiceStatus>>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub warning: Option<String>,
    pub mem_mib: Option<i32>,
    pub vcpus: Option<i32>,
    pub build: Option<Json<BuildSummary>>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
}

impl DeploymentRow {
    pub fn status(&self) -> DeploymentStatus {
        // Only this module writes the column, always from `DeploymentStatus::as_str`.
        DeploymentStatus::parse(&self.status).unwrap_or(DeploymentStatus::Failed)
    }

    pub fn into_deployment(self) -> Deployment {
        let status = self.status();
        Deployment {
            id: self.id,
            project: self.project,
            kind: WorkloadKind::parse(&self.kind).unwrap_or_default(),
            status,
            error: self.error,
            error_code: self.error_code,
            warning: self.warning,
            mem_mib: self.mem_mib.map(|m| m as u32),
            vcpus: self.vcpus.map(|c| c as u8),
            build: self.build.map(|b| b.0),
            host: self.host,
            vm: self.vm.map(|v| v.0),
            internal_url: self.internal_url,
            public_url: self.public_url,
            services: self.services.0,
            created_at_unix: self.created_at_unix.max(0) as u64,
            updated_at_unix: self.updated_at_unix.max(0) as u64,
        }
    }
}

// ---------------------------------------------------------------- hosts

pub async fn upsert_host(db: &PgPool, name: &str, agent_url: &str, max_vms: u32) -> Result<()> {
    sqlx::query(
        "INSERT INTO hosts (name, agent_url, max_vms) VALUES ($1, $2, $3)
         ON CONFLICT (name) DO UPDATE SET agent_url = EXCLUDED.agent_url, max_vms = EXCLUDED.max_vms",
    )
    .bind(name)
    .bind(agent_url)
    .bind(max_vms as i32)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn touch_host(db: &PgPool, name: &str) -> Result<()> {
    sqlx::query("UPDATE hosts SET last_seen = now() WHERE name = $1")
        .bind(name)
        .execute(db)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- projects

/// Returns false if a project with that name already exists.
pub async fn insert_project(db: &PgPool, name: &str, source: &str, manifest: &Manifest) -> Result<bool> {
    let done = sqlx::query(
        "INSERT INTO projects (name, source, manifest) VALUES ($1, $2, $3) ON CONFLICT (name) DO NOTHING",
    )
    .bind(name)
    .bind(source)
    .bind(Json(manifest))
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn list_projects(db: &PgPool) -> Result<Vec<Project>> {
    let rows: Vec<ProjectRow> = sqlx::query_as(
        "SELECT name, source, manifest, current_deployment FROM projects ORDER BY name",
    )
    .fetch_all(db)
    .await?;
    let ids: Vec<String> = rows.iter().filter_map(|r| r.current_deployment.clone()).collect();
    let deployments: Vec<DeploymentRow> =
        sqlx::query_as(&format!("SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE id = ANY($1)"))
            .bind(&ids)
            .fetch_all(db)
            .await?;
    let mut by_id: HashMap<String, Deployment> = deployments
        .into_iter()
        .map(|d| (d.id.clone(), d.into_deployment()))
        .collect();
    Ok(rows
        .into_iter()
        .map(|r| {
            let deployment = r.current_deployment.as_ref().and_then(|id| by_id.remove(id));
            to_project(r, deployment)
        })
        .collect())
}

pub async fn get_project(db: &PgPool, name: &str) -> Result<Option<Project>> {
    let row: Option<ProjectRow> = sqlx::query_as(
        "SELECT name, source, manifest, current_deployment FROM projects WHERE name = $1",
    )
    .bind(name)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let deployment = match &row.current_deployment {
        Some(id) => get_deployment(db, id).await?.map(DeploymentRow::into_deployment),
        None => None,
    };
    Ok(Some(to_project(row, deployment)))
}

fn to_project(r: ProjectRow, deployment: Option<Deployment>) -> Project {
    Project {
        name: r.name,
        path: r.source,
        manifest: r.manifest.0,
        deployment,
    }
}

pub async fn update_manifest(db: &PgPool, name: &str, manifest: &Manifest) -> Result<()> {
    sqlx::query("UPDATE projects SET manifest = $2 WHERE name = $1")
        .bind(name)
        .bind(Json(manifest))
        .execute(db)
        .await?;
    Ok(())
}

/// The size a user asked for, kept for the project's later deploys. None leaves a value as it is.
pub async fn save_app_size(db: &PgPool, project: &str, mem_mib: Option<u32>, vcpus: Option<u8>) -> Result<()> {
    sqlx::query("UPDATE projects SET mem_mib = COALESCE($2, mem_mib), vcpus = COALESCE($3, vcpus) WHERE name = $1")
        .bind(project)
        .bind(mem_mib.map(|m| m as i32))
        .bind(vcpus.map(i32::from))
        .execute(db)
        .await?;
    Ok(())
}

/// (memory in MiB, CPUs) saved by [`save_app_size`].
pub async fn app_size(db: &PgPool, project: &str) -> Result<(Option<u32>, Option<u8>)> {
    let row: Option<(Option<i32>, Option<i32>)> = sqlx::query_as("SELECT mem_mib, vcpus FROM projects WHERE name = $1")
        .bind(project)
        .fetch_optional(db)
        .await?;
    let (mem, vcpus) = row.unwrap_or_default();
    Ok((mem.map(|m| m as u32), vcpus.map(|c| c as u8)))
}

pub async fn set_current_deployment(db: &PgPool, project: &str, id: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE projects SET current_deployment = $2 WHERE name = $1")
        .bind(project)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Clears the project's current deployment only if it is still `id`.
pub async fn clear_current_if(db: &PgPool, project: &str, id: &str) -> Result<()> {
    sqlx::query("UPDATE projects SET current_deployment = NULL WHERE name = $1 AND current_deployment = $2")
        .bind(project)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes the project with its deployment history, service records and unfinished jobs.
pub async fn delete_project(db: &PgPool, name: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE projects SET current_deployment = NULL WHERE name = $1")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM jobs WHERE project = $1 AND state = 'queued'")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM projects WHERE name = $1")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------- deployments

pub async fn get_deployment(db: &PgPool, id: &str) -> Result<Option<DeploymentRow>> {
    Ok(sqlx::query_as(&format!("SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?)
}

/// Newest first.
pub async fn list_deployments(db: &PgPool, project: &str, limit: i64) -> Result<Vec<Deployment>> {
    let rows: Vec<DeploymentRow> = sqlx::query_as(&format!(
        "SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE project = $1
         ORDER BY created_at DESC, id DESC LIMIT $2"
    ))
    .bind(project)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(DeploymentRow::into_deployment).collect())
}

/// Most recent deployment of a project that has (or had) a VM; used for logs.
pub async fn latest_deployment_with_vm(db: &PgPool, project: &str) -> Result<Option<DeploymentRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE project = $1 AND vm IS NOT NULL
         ORDER BY created_at DESC, id DESC LIMIT 1"
    ))
    .bind(project)
    .fetch_optional(db)
    .await?)
}

/// Deployments whose rows matter to reconciliation: those that should have a live VM.
pub async fn deployments_in_status(db: &PgPool, statuses: &[DeploymentStatus]) -> Result<Vec<DeploymentRow>> {
    let names: Vec<&str> = statuses.iter().map(|s| s.as_str()).collect();
    Ok(sqlx::query_as(&format!("SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE status = ANY($1)"))
        .bind(&names)
        .fetch_all(db)
        .await?)
}

/// For VM ids found on a host: which belong to us, with their status and whether they are the
/// newest deployment of their project (kept for logs).
pub async fn classify_vm_ids(db: &PgPool, ids: &[String]) -> Result<HashMap<String, (DeploymentStatus, bool)>> {
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT d.id, d.status,
                d.id = (SELECT l.id FROM deployments l WHERE l.project = d.project
                        ORDER BY l.created_at DESC, l.id DESC LIMIT 1) AS is_latest
         FROM deployments d WHERE d.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, status, latest)| {
            let status = DeploymentStatus::parse(&status).unwrap_or(DeploymentStatus::Failed);
            (id, (status, latest))
        })
        .collect())
}

pub async fn set_deployment_status(db: &PgPool, id: &str, status: DeploymentStatus) -> Result<()> {
    sqlx::query("UPDATE deployments SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(status.as_str())
        .execute(db)
        .await?;
    Ok(())
}

/// Only moves `from` -> `to`; returns whether it did (guards against racing a stop or a cancel).
pub async fn transition_deployment(
    db: &PgPool,
    id: &str,
    from: &[DeploymentStatus],
    to: DeploymentStatus,
) -> Result<bool> {
    fail_or_transition(db, id, from, to, None).await
}

/// Moves `from` -> `failed` with the error and its code (`proto::error_code`).
pub async fn fail_deployment(
    db: &PgPool,
    id: &str,
    from: &[DeploymentStatus],
    error: &str,
    code: &str,
) -> Result<bool> {
    fail_or_transition(db, id, from, DeploymentStatus::Failed, Some((error, code))).await
}

async fn fail_or_transition(
    db: &PgPool,
    id: &str,
    from: &[DeploymentStatus],
    to: DeploymentStatus,
    error: Option<(&str, &str)>,
) -> Result<bool> {
    let from: Vec<&str> = from.iter().map(|s| s.as_str()).collect();
    let done = sqlx::query(
        "UPDATE deployments SET status = $3, error = COALESCE($4, error),
                error_code = COALESCE($5, error_code), updated_at = now()
         WHERE id = $1 AND status = ANY($2)",
    )
    .bind(id)
    .bind(&from)
    .bind(to.as_str())
    .bind(error.map(|e| e.0))
    .bind(error.map(|e| e.1))
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn set_deployment_build(db: &PgPool, id: &str, build: &BuildSummary) -> Result<()> {
    sqlx::query("UPDATE deployments SET build = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(Json(build))
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_deployment_services(db: &PgPool, id: &str, services: &[ServiceStatus]) -> Result<()> {
    sqlx::query("UPDATE deployments SET services = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(Json(services))
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_deployment_host(db: &PgPool, id: &str, host: &str) -> Result<()> {
    sqlx::query("UPDATE deployments SET host = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(host)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_deployment_size(db: &PgPool, id: &str, mem_mib: u32, vcpus: u8) -> Result<()> {
    sqlx::query("UPDATE deployments SET mem_mib = $2, vcpus = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(mem_mib as i32)
        .bind(i32::from(vcpus))
        .execute(db)
        .await?;
    Ok(())
}

/// Sets the warning of a running deployment that has none yet; returns whether it did.
pub async fn warn_deployment(db: &PgPool, id: &str, warning: &str) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE deployments SET warning = $2, updated_at = now()
         WHERE id = $1 AND status = 'running' AND warning IS NULL",
    )
    .bind(id)
    .bind(warning)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn set_deployment_vm(
    db: &PgPool,
    id: &str,
    vm: &VmInfo,
    internal_url: Option<&str>,
    public_url: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE deployments SET vm = $2, internal_url = $3, public_url = $4, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(Json(vm))
    .bind(internal_url)
    .bind(public_url)
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- logs

pub async fn append_logs(db: &PgPool, deployment: &str, kind: LogKind, lines: &[String]) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO deployment_logs (deployment, kind, line)
         SELECT $1, $2, line FROM unnest($3::text[]) WITH ORDINALITY AS t(line, n) ORDER BY n",
    )
    .bind(deployment)
    .bind(kind.as_str())
    .bind(lines)
    .execute(db)
    .await?;
    Ok(())
}

/// One pipeline event (`kind = deploy`). Never fails the deploy: it is only a log.
pub async fn event(db: &PgPool, deployment: &str, line: impl Into<String>) {
    let line = line.into();
    tracing::info!(deployment, "{line}");
    if let Err(e) = append_logs(db, deployment, LogKind::Deploy, &[line]).await {
        tracing::warn!(deployment, error = %format!("{e:#}"), "could not store deploy event");
    }
}

/// The last `limit` stored lines of one kind, oldest first.
pub async fn read_logs(db: &PgPool, deployment: &str, kind: LogKind, limit: i64) -> Result<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT line FROM (
             SELECT id, line FROM deployment_logs WHERE deployment = $1 AND kind = $2
             ORDER BY id DESC LIMIT $3) t
         ORDER BY id",
    )
    .bind(deployment)
    .bind(kind.as_str())
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(l,)| l).collect())
}

/// Newest deployment of a project that has stored logs of this kind.
pub async fn latest_with_logs(db: &PgPool, project: &str, kind: LogKind) -> Result<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT d.id FROM deployments d
         WHERE d.project = $1
           AND EXISTS (SELECT 1 FROM deployment_logs l WHERE l.deployment = d.id AND l.kind = $2)
         ORDER BY d.created_at DESC, d.id DESC LIMIT 1",
    )
    .bind(project)
    .bind(kind.as_str())
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id,)| id))
}

/// Newest deployment of a project (any status).
pub async fn latest_deployment(db: &PgPool, project: &str) -> Result<Option<DeploymentRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {DEPLOYMENT_COLUMNS} FROM deployments WHERE project = $1
         ORDER BY created_at DESC, id DESC LIMIT 1"
    ))
    .bind(project)
    .fetch_optional(db)
    .await?)
}

// ---------------------------------------------------------------- services

/// `postgres`, `redis`, ...: the serde name of a service kind.
pub fn kind_str(kind: ServiceKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

pub fn parse_kind(s: &str) -> Option<ServiceKind> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

const SERVICE_COLUMNS: &str = "project, kind, mode, status, detail, requested, vm_id, host, ip, port, net_index, \
     volume, size_mib, image, env_names, secret_ref";

#[derive(Debug, Clone, FromRow)]
pub struct ServiceRow {
    pub project: String,
    pub kind: String,
    pub mode: String,
    pub status: String,
    pub detail: String,
    pub requested: bool,
    pub vm_id: Option<String>,
    pub host: Option<String>,
    pub ip: Option<String>,
    pub port: Option<i32>,
    pub net_index: Option<i32>,
    pub volume: Option<String>,
    pub size_mib: Option<i32>,
    pub image: Option<String>,
    pub env_names: Json<Vec<String>>,
    pub secret_ref: Option<String>,
}

impl ServiceRow {
    pub fn kind(&self) -> Option<ServiceKind> {
        parse_kind(&self.kind)
    }
}

/// Shared mode: only the status (the shared server has no VM).
pub async fn upsert_service_instance(db: &PgPool, project: &str, status: &ServiceStatus) -> Result<()> {
    sqlx::query(
        "INSERT INTO service_instances (project, kind, status, detail, mode) VALUES ($1, $2, $3, $4, 'shared')
         ON CONFLICT (project, kind) DO UPDATE
         SET status = EXCLUDED.status, detail = EXCLUDED.detail, updated_at = now()",
    )
    .bind(project)
    .bind(kind_str(status.kind))
    .bind(if status.ready { "ready" } else { "pending" })
    .bind(&status.detail)
    .execute(db)
    .await?;
    Ok(())
}

/// What a database VM looks like once it is up.
pub struct VmService<'a> {
    pub vm_id: &'a str,
    pub host: &'a str,
    pub ip: &'a str,
    pub port: u16,
    pub net_index: u8,
    pub volume: &'a str,
    pub size_mib: u32,
    pub image: &'a str,
    pub env_names: Vec<String>,
    pub secret_ref: &'a str,
    pub ready: bool,
    pub detail: &'a str,
}

pub async fn record_vm_service(db: &PgPool, project: &str, kind: ServiceKind, v: &VmService<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO service_instances
           (project, kind, mode, status, detail, vm_id, host, ip, port, net_index, volume, size_mib, image,
            env_names, secret_ref)
         VALUES ($1, $2, 'vm', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         ON CONFLICT (project, kind) DO UPDATE
         SET mode = 'vm', status = EXCLUDED.status, detail = EXCLUDED.detail, vm_id = EXCLUDED.vm_id,
             host = EXCLUDED.host, ip = EXCLUDED.ip, port = EXCLUDED.port, net_index = EXCLUDED.net_index,
             volume = EXCLUDED.volume, size_mib = EXCLUDED.size_mib, image = EXCLUDED.image,
             env_names = EXCLUDED.env_names, secret_ref = EXCLUDED.secret_ref, updated_at = now()",
    )
    .bind(project)
    .bind(kind_str(kind))
    .bind(if v.ready { "ready" } else { "pending" })
    .bind(v.detail)
    .bind(v.vm_id)
    .bind(v.host)
    .bind(v.ip)
    .bind(i32::from(v.port))
    .bind(i32::from(v.net_index))
    .bind(v.volume)
    .bind(v.size_mib as i32)
    .bind(v.image)
    .bind(Json(&v.env_names))
    .bind(v.secret_ref)
    .execute(db)
    .await?;
    Ok(())
}

/// A project's bucket (kind `object_storage`). No `vm_id`: the VM is shared.
pub struct BucketService<'a> {
    pub host: &'a str,
    pub ip: &'a str,
    pub port: u16,
    pub limit_mib: Option<u32>,
    pub image: &'a str,
    /// Empty: keep the recorded ones.
    pub env_names: &'a [String],
    pub secret_ref: &'a str,
    pub ready: bool,
    pub detail: &'a str,
}

pub async fn record_bucket_service(db: &PgPool, project: &str, b: &BucketService<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO service_instances
           (project, kind, mode, status, detail, host, ip, port, size_mib, image, env_names, secret_ref)
         VALUES ($1, 'object_storage', 'bucket', $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (project, kind) DO UPDATE
         SET mode = 'bucket', status = EXCLUDED.status, detail = EXCLUDED.detail, host = EXCLUDED.host,
             ip = EXCLUDED.ip, port = EXCLUDED.port, size_mib = EXCLUDED.size_mib, image = EXCLUDED.image,
             env_names = CASE WHEN EXCLUDED.env_names = '[]'::jsonb THEN service_instances.env_names
                              ELSE EXCLUDED.env_names END,
             secret_ref = EXCLUDED.secret_ref, updated_at = now()",
    )
    .bind(project)
    .bind(if b.ready { "ready" } else { "pending" })
    .bind(b.detail)
    .bind(b.host)
    .bind(b.ip)
    .bind(i32::from(b.port))
    .bind(b.limit_mib.map(|s| s as i32))
    .bind(b.image)
    .bind(Json(b.env_names))
    .bind(b.secret_ref)
    .execute(db)
    .await?;
    Ok(())
}

/// How many projects have a bucket in use on `host`.
pub async fn bucket_count(db: &PgPool, host: &str) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM service_instances WHERE mode = 'bucket' AND host = $1")
        .bind(host)
        .fetch_one(db)
        .await?)
}

/// A host's shared storage VM.
#[derive(Debug, Clone, FromRow)]
pub struct StorageNode {
    pub host: String,
    pub vm_id: String,
    pub net_index: i32,
    /// By the kill switch; see [`mark_all_stopped`].
    pub stopped: bool,
}

pub async fn get_storage_node(db: &PgPool, host: &str) -> Result<Option<StorageNode>> {
    Ok(sqlx::query_as("SELECT host, vm_id, net_index, stopped FROM storage_nodes WHERE host = $1")
        .bind(host)
        .fetch_optional(db)
        .await?)
}

pub async fn record_storage_node(db: &PgPool, host: &str, vm: &VmInfo, size_mib: u32) -> Result<()> {
    sqlx::query(
        "INSERT INTO storage_nodes (host, vm_id, ip, net_index, size_mib) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (host) DO UPDATE
         SET vm_id = EXCLUDED.vm_id, ip = EXCLUDED.ip, net_index = EXCLUDED.net_index,
             size_mib = EXCLUDED.size_mib, stopped = false, updated_at = now()",
    )
    .bind(host)
    .bind(&vm.id)
    .bind(&vm.guest_ip)
    .bind(i32::from(vm.index))
    .bind(size_mib as i32)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_storage_node(db: &PgPool, host: &str) -> Result<()> {
    sqlx::query("DELETE FROM storage_nodes WHERE host = $1").bind(host).execute(db).await?;
    Ok(())
}

pub async fn set_storage_stopped(db: &PgPool, host: &str) -> Result<()> {
    sqlx::query("UPDATE storage_nodes SET stopped = true, updated_at = now() WHERE host = $1")
        .bind(host)
        .execute(db)
        .await?;
    Ok(())
}

/// Does a deployed app (or a deploy in progress) use a bucket on `host`?
pub async fn bucket_in_use(db: &PgPool, host: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM service_instances s JOIN deployments d ON d.project = s.project
         WHERE s.mode = 'bucket' AND s.host = $1 AND d.status IN ('provisioning', 'building', 'booting', 'running'))",
    )
    .bind(host)
    .fetch_one(db)
    .await?)
}

/// Not for a service that is being removed or was stopped: that status stays until a deploy
/// records a new one.
pub async fn set_service_status(db: &PgPool, project: &str, kind: ServiceKind, ready: bool, detail: &str) -> Result<()> {
    sqlx::query(
        "UPDATE service_instances SET status = $3, detail = $4, updated_at = now()
         WHERE project = $1 AND kind = $2 AND status NOT IN ('removing', 'stopped')",
    )
    .bind(project)
    .bind(kind_str(kind))
    .bind(if ready { "ready" } else { "pending" })
    .bind(detail)
    .execute(db)
    .await?;
    Ok(())
}

/// `service_instances.status` from the start of a removal until the row is gone. A deploy (or
/// adding the service) that wants it back records a new status.
pub const SERVICE_REMOVING: &str = "removing";

/// To be called before the service's VM is deleted: reconcile then does not take it for lost.
pub async fn mark_service_removing(db: &PgPool, project: &str, kind: &str) -> Result<()> {
    sqlx::query(
        "UPDATE service_instances SET status = $3, detail = 'being deleted; if this stays, run the delete again',
         updated_at = now() WHERE project = $1 AND kind = $2",
    )
    .bind(project)
    .bind(kind)
    .bind(SERVICE_REMOVING)
    .execute(db)
    .await?;
    Ok(())
}

/// `service_instances.status` of a database whose VM the kill switch stopped. Reconcile leaves it
/// alone; the next deploy starts it and records a new status.
pub const SERVICE_STOPPED: &str = "stopped";

/// Deployment ids changed by [`mark_all_stopped`].
pub struct MarkedStopped {
    pub stopped: Vec<String>,
    pub cancelled: Vec<String>,
}

/// The kill switch, first step: everything is recorded as stopped at once. Running deployments
/// become `stopped`, those in the queue or in progress `cancelled`.
pub async fn mark_all_stopped(db: &PgPool) -> Result<MarkedStopped> {
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE jobs SET state = 'cancelled', updated_at = now() WHERE state = 'queued'").execute(&mut *tx).await?;
    let cancelled = sqlx::query_scalar(
        "UPDATE deployments SET status = 'cancelled', updated_at = now()
         WHERE status IN ('queued', 'provisioning', 'building', 'booting') RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let stopped = sqlx::query_scalar(
        "UPDATE deployments SET status = 'stopped', updated_at = now() WHERE status = 'running' RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE service_instances SET status = $1, detail = 'stopped by stop-all; the next deploy starts it again',
         updated_at = now() WHERE mode = 'vm' AND status <> $2",
    )
    .bind(SERVICE_STOPPED)
    .bind(SERVICE_REMOVING)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE storage_nodes SET stopped = true, updated_at = now()").execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(MarkedStopped { stopped, cancelled })
}

/// No project points at a deployment that is not running.
pub async fn clear_stopped_current(db: &PgPool) -> Result<()> {
    sqlx::query(
        "UPDATE projects p SET current_deployment = NULL FROM deployments d
         WHERE d.id = p.current_deployment AND d.status IN ('stopped', 'cancelled')",
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Marks a service as wanted even though the analyzer did not detect it.
pub async fn request_service(db: &PgPool, project: &str, kind: ServiceKind) -> Result<()> {
    sqlx::query(
        "INSERT INTO service_instances (project, kind, status, detail, requested)
         VALUES ($1, $2, 'pending', 'requested', true)
         ON CONFLICT (project, kind) DO UPDATE SET requested = true, updated_at = now()",
    )
    .bind(project)
    .bind(kind_str(kind))
    .execute(db)
    .await?;
    Ok(())
}

pub async fn list_services(db: &PgPool, project: &str) -> Result<Vec<ServiceRow>> {
    Ok(sqlx::query_as(&format!("SELECT {SERVICE_COLUMNS} FROM service_instances WHERE project = $1 ORDER BY kind"))
        .bind(project)
        .fetch_all(db)
        .await?)
}

pub async fn get_service(db: &PgPool, project: &str, kind: ServiceKind) -> Result<Option<ServiceRow>> {
    Ok(sqlx::query_as(&format!("SELECT {SERVICE_COLUMNS} FROM service_instances WHERE project = $1 AND kind = $2"))
        .bind(project)
        .bind(kind_str(kind))
        .fetch_optional(db)
        .await?)
}

/// Every service that runs in its own VM (for reconcile).
pub async fn vm_services(db: &PgPool) -> Result<Vec<ServiceRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {SERVICE_COLUMNS} FROM service_instances WHERE mode = 'vm' AND vm_id IS NOT NULL"
    ))
    .fetch_all(db)
    .await?)
}

pub async fn delete_service(db: &PgPool, project: &str, kind: ServiceKind) -> Result<()> {
    sqlx::query("DELETE FROM service_instances WHERE project = $1 AND kind = $2")
        .bind(project)
        .bind(kind_str(kind))
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_service_size(db: &PgPool, project: &str, kind: ServiceKind, size_mib: u32) -> Result<()> {
    sqlx::query("UPDATE service_instances SET size_mib = $3, updated_at = now() WHERE project = $1 AND kind = $2")
        .bind(project)
        .bind(kind_str(kind))
        .bind(size_mib as i32)
        .execute(db)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- app volumes

#[derive(Debug, Clone, FromRow)]
pub struct AppVolumeRow {
    pub project: String,
    pub volume: String,
    pub mount: String,
    pub size_mib: i32,
    pub host: String,
}

pub async fn get_app_volume(db: &PgPool, project: &str) -> Result<Option<AppVolumeRow>> {
    Ok(sqlx::query_as("SELECT project, volume, mount, size_mib, host FROM app_volumes WHERE project = $1")
        .bind(project)
        .fetch_optional(db)
        .await?)
}

pub async fn app_volumes(db: &PgPool) -> Result<Vec<AppVolumeRow>> {
    Ok(sqlx::query_as("SELECT project, volume, mount, size_mib, host FROM app_volumes").fetch_all(db).await?)
}

pub async fn put_app_volume(db: &PgPool, v: &AppVolumeRow) -> Result<()> {
    sqlx::query(
        "INSERT INTO app_volumes (project, volume, mount, size_mib, host) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (project) DO UPDATE SET mount = EXCLUDED.mount, size_mib = EXCLUDED.size_mib, updated_at = now()",
    )
    .bind(&v.project)
    .bind(&v.volume)
    .bind(&v.mount)
    .bind(v.size_mib)
    .bind(&v.host)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_app_volume_size(db: &PgPool, project: &str, size_mib: u32) -> Result<()> {
    sqlx::query("UPDATE app_volumes SET size_mib = $2, updated_at = now() WHERE project = $1")
        .bind(project)
        .bind(size_mib as i32)
        .execute(db)
        .await?;
    Ok(())
}

/// False: the project had none.
pub async fn delete_app_volume(db: &PgPool, project: &str) -> Result<bool> {
    let done = sqlx::query("DELETE FROM app_volumes WHERE project = $1").bind(project).execute(db).await?;
    Ok(done.rows_affected() == 1)
}
