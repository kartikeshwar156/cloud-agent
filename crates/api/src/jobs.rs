//! Postgres-backed job queue and the workers that drain it.
//!
//! Claiming uses `FOR UPDATE SKIP LOCKED`, so several workers (or later, several control-plane
//! processes) never take the same job. A partial unique index allows only one running job per
//! project, so two deploys of one project never overlap. Jobs left `running` by a crash are put
//! back in the queue on start (one control-plane process for now; with several, this would
//! need a lease timeout instead).

use std::time::Duration;

use anyhow::{Context, Result};
use proto::{DeployRequest, Deployment, DeploymentStatus};
use serde_json::{json, Value};
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};
use tokio::task::JoinHandle;

use crate::{db, deploy, AppState};

pub const KIND_DEPLOY: &str = "deploy";

#[derive(Debug, FromRow)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub project: String,
    pub payload: Value,
    pub attempts: i32,
    pub max_attempts: i32,
}

/// Records a queued deployment and its job in one transaction. Older deploys of the same
/// project that have not started yet are cancelled: only the newest request matters.
pub async fn enqueue_deploy(db: &PgPool, project: &str, id: &str, req: &DeployRequest) -> Result<Deployment> {
    let mut tx = db.begin().await?;
    cancel_queued_in(&mut tx, project).await?;
    sqlx::query("INSERT INTO deployments (id, project, kind, status, request) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(project)
        .bind(req.kind.unwrap_or_default().as_str())
        .bind(DeploymentStatus::Queued.as_str())
        .bind(Json(req))
        .execute(&mut *tx)
        .await
        .context("recording the deployment")?;
    sqlx::query("INSERT INTO jobs (kind, project, payload, max_attempts) VALUES ($1, $2, $3, 1)")
        .bind(KIND_DEPLOY)
        .bind(project)
        .bind(json!({ "deployment_id": id }))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    db::get_deployment(db, id)
        .await?
        .map(db::DeploymentRow::into_deployment)
        .context("deployment vanished right after insert")
}

/// Cancels deploys of `project` that are still waiting in the queue. Returns how many.
pub async fn cancel_queued(db: &PgPool, project: &str) -> Result<u64> {
    let mut tx = db.begin().await?;
    let n = cancel_queued_in(&mut tx, project).await?;
    tx.commit().await?;
    Ok(n)
}

async fn cancel_queued_in(tx: &mut sqlx::PgConnection, project: &str) -> Result<u64> {
    let ids: Vec<(Option<String>,)> = sqlx::query_as(
        "UPDATE jobs SET state = 'cancelled', updated_at = now()
         WHERE project = $1 AND state = 'queued'
         RETURNING payload->>'deployment_id'",
    )
    .bind(project)
    .fetch_all(&mut *tx)
    .await?;
    let ids: Vec<String> = ids.into_iter().filter_map(|(id,)| id).collect();
    sqlx::query(
        "UPDATE deployments SET status = 'cancelled', updated_at = now()
         WHERE id = ANY($1) AND status = 'queued'",
    )
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    Ok(ids.len() as u64)
}

pub async fn has_running(db: &PgPool, project: &str) -> Result<bool> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM jobs WHERE project = $1 AND state = 'running'")
        .bind(project)
        .fetch_one(db)
        .await?;
    Ok(n > 0)
}

/// Takes the oldest runnable job whose project has no other job running.
pub async fn claim(db: &PgPool) -> Result<Option<Job>> {
    let res = sqlx::query_as::<_, Job>(
        "UPDATE jobs SET state = 'running', attempts = attempts + 1, locked_at = now(), updated_at = now()
         WHERE id = (
             SELECT j.id FROM jobs j
             WHERE j.state = 'queued' AND j.run_after <= now()
               AND NOT EXISTS (SELECT 1 FROM jobs r WHERE r.project = j.project AND r.state = 'running')
             ORDER BY j.run_after, j.id
             FOR UPDATE SKIP LOCKED
             LIMIT 1)
         RETURNING id, kind, project, payload, attempts, max_attempts",
    )
    .fetch_optional(db)
    .await;
    match res {
        Ok(job) => Ok(job),
        // Another worker started a job for the same project at the same moment.
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23505") => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub async fn complete(db: &PgPool, id: i64) -> Result<()> {
    sqlx::query("UPDATE jobs SET state = 'done', locked_at = NULL, updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

async fn cancel(db: &PgPool, id: i64) -> Result<()> {
    sqlx::query("UPDATE jobs SET state = 'cancelled', locked_at = NULL, updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Retries with a growing delay until `max_attempts`, then gives up.
pub async fn fail(db: &PgPool, job: &Job, error: &str) -> Result<()> {
    let retry = job.attempts < job.max_attempts;
    let delay_secs = 5 * i64::from(job.attempts).pow(2);
    sqlx::query(
        "UPDATE jobs SET state = $2, last_error = $3, locked_at = NULL, updated_at = now(),
                run_after = now() + make_interval(secs => $4)
         WHERE id = $1",
    )
    .bind(job.id)
    .bind(if retry { "queued" } else { "failed" })
    .bind(error)
    .bind(delay_secs as f64)
    .execute(db)
    .await?;
    Ok(())
}

/// Puts jobs a crashed process left `running` back in the queue. Their deployments go back to
/// `queued`; the deploy step is idempotent (it builds again, and removes a half-created VM
/// before booting; a build still running on the host is joined, not started twice).
pub async fn recover_interrupted(db: &PgPool) -> Result<u64> {
    let mut tx = db.begin().await?;
    let ids: Vec<(Option<String>,)> = sqlx::query_as(
        "UPDATE jobs SET state = 'queued', locked_at = NULL, updated_at = now()
         WHERE state = 'running' RETURNING payload->>'deployment_id'",
    )
    .fetch_all(&mut *tx)
    .await?;
    let ids: Vec<String> = ids.into_iter().filter_map(|(id,)| id).collect();
    sqlx::query(
        "UPDATE deployments SET status = 'queued', updated_at = now()
         WHERE id = ANY($1) AND status IN ('provisioning', 'building', 'booting')",
    )
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ids.len() as u64)
}

/// Claims and runs one job. Returns false when the queue had nothing runnable.
pub async fn run_one(st: &AppState) -> Result<bool> {
    let Some(job) = claim(&st.db).await? else {
        return Ok(false);
    };
    tracing::info!(job = job.id, kind = %job.kind, project = %job.project, attempt = job.attempts, "job started");
    let result = match job.kind.as_str() {
        KIND_DEPLOY => match job.payload["deployment_id"].as_str() {
            Some(id) => match run_deploy(st, id).await {
                Some(result) => result,
                None => {
                    cancel(&st.db, job.id).await?;
                    tracing::info!(job = job.id, "job ended by the kill switch");
                    return Ok(true);
                }
            },
            None => Err(anyhow::anyhow!("deploy job without deployment_id")),
        },
        other => Err(anyhow::anyhow!("unknown job kind `{other}`")),
    };
    match result {
        Ok(()) => {
            complete(&st.db, job.id).await?;
            tracing::info!(job = job.id, "job done");
        }
        Err(e) => {
            let msg = format!("{e:#}");
            tracing::warn!(job = job.id, error = %msg, "job failed");
            fail(&st.db, &job, &msg).await?;
        }
    }
    Ok(true)
}

/// Runs a deploy as its own task, which the kill switch can end. None: it was ended.
async fn run_deploy(st: &AppState, id: &str) -> Option<Result<()>> {
    let task = tokio::spawn({
        let (st, id) = (st.clone(), id.to_string());
        async move { deploy::execute(&st, &id).await }
    });
    st.deploys.lock().expect("not poisoned").insert(id.to_string(), task.abort_handle());
    let mut on_drop = EndOnDrop { st, id, task };
    match (&mut on_drop.task).await {
        Ok(result) => Some(result),
        Err(e) if e.is_cancelled() => None,
        Err(e) => Some(Err(anyhow::anyhow!("the deploy crashed: {e}"))),
    }
}

/// If the worker itself is stopped, its deploy ends with it.
struct EndOnDrop<'a> {
    st: &'a AppState,
    id: &'a str,
    task: JoinHandle<Result<()>>,
}

impl Drop for EndOnDrop<'_> {
    fn drop(&mut self) {
        self.task.abort();
        self.st.deploys.lock().expect("not poisoned").remove(self.id);
    }
}

pub fn spawn_workers(st: &AppState) -> Vec<JoinHandle<()>> {
    (0..st.cfg.deploy_workers)
        .map(|n| {
            let st = st.clone();
            tokio::spawn(async move {
                loop {
                    match run_one(&st).await {
                        Ok(true) => continue,
                        Ok(false) => {
                            tokio::select! {
                                _ = st.jobs_notify.notified() => {}
                                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                            }
                        }
                        Err(e) => {
                            tracing::error!(worker = n, error = %format!("{e:#}"), "job worker error");
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    }
                }
            })
        })
        .collect()
}
