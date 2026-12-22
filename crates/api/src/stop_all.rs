//! The kill switch (`ca stop-all`): stops every VM on every host.
//!
//! It only stops. The data, passwords and addresses are kept, and new deploys are not blocked: a
//! project's databases start again with its next deploy, the storage VM with the next deploy of
//! a project that has a bucket. Nothing else starts them: not reconcile, not a restart of the
//! host agent or of the machine.

use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::{db, hostagent, AppState};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// Every VM that was stopped (apps, databases, storage).
    pub stopped: Vec<String>,
    /// Deploys that were queued or in progress.
    pub cancelled_deploys: Vec<String>,
    /// VMs that could not be stopped in time.
    pub failed: Vec<String>,
    /// Hosts whose agent could not be reached: their VMs still run.
    pub unreachable_hosts: Vec<String>,
}

pub async fn run(st: &AppState) -> Result<Report> {
    let _reconcile = st.reconcile_lock.lock().await;
    let _storage = st.storage_lock.lock().await;

    // Marked first: from here on nothing takes a missing VM for a lost one.
    let marked = db::mark_all_stopped(&st.db).await?;
    end_deploys(st, marked.cancelled.iter().chain(&marked.stopped)).await;
    // After the deploys have ended: one of them may just have made itself the current one.
    db::clear_stopped_current(&st.db).await?;

    let mut report = Report { cancelled_deploys: marked.cancelled, ..Default::default() };
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    for host in hosts {
        match hostagent::stop_all(&st.http, &host.agent_url).await {
            Ok(r) => {
                report.stopped.extend(r.stopped);
                report.failed.extend(r.failed);
                st.scheduler.lock().await.set_running(&host.name, 0);
            }
            Err(e) => {
                tracing::error!(host = %host.name, error = %format!("{e:#}"), "could not stop the VMs of this host");
                report.unreachable_hosts.push(host.name);
            }
        }
    }
    tracing::warn!(?report, "all VMs stopped on request");
    Ok(report)
}

/// Ends the deploy tasks and waits until they have ended, so none of them creates a VM later.
async fn end_deploys(st: &AppState, ids: impl Iterator<Item = &String>) {
    let tasks: Vec<_> = {
        let deploys = st.deploys.lock().expect("not poisoned");
        ids.filter_map(|id| deploys.get(id).cloned()).collect()
    };
    for t in &tasks {
        t.abort();
    }
    while tasks.iter().any(|t| !t.is_finished()) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
