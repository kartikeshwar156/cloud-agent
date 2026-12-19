//! Keeps the database honest about what the host agents actually run. Runs on start and every
//! `CA_RECONCILE_SECS`.
//!
//! - A `running` deployment whose VM is gone or has exited becomes `failed`, and the project
//!   no longer points at it.
//! - A VM we created whose deployment is stopped or cancelled, or failed and superseded by a
//!   newer deployment, is deleted. The newest failed one is kept, so its logs stay readable.
//! - A VM we know nothing about (e.g. one made by hand with `curl .../vms`) is only reported.
//! - A project's database VM is never removed here and never marked failed. If its host agent
//!   no longer has it at all, it is created again, on its volume and its old IP. (One that is
//!   merely down is booted again by the host agent itself.)
//! - The scheduler's VM count per host is reset to what the host reports.

use std::collections::HashMap;

use anyhow::Result;
use proto::{error_code, DeploymentStatus as S};
use serde::Serialize;
use tokio::task::JoinHandle;

use crate::{db, dbvm, hostagent, AppState};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// Deployments marked failed because their VM was missing or had exited.
    pub lost: Vec<String>,
    /// Leftover VMs of ours that were deleted.
    pub removed: Vec<String>,
    /// VMs on a host that the control plane did not create.
    pub unknown: Vec<String>,
    /// Database VMs that were missing and were created again on their volume.
    pub repaired: Vec<String>,
    /// Hosts whose agent could not be reached (nothing was changed for them).
    pub unreachable_hosts: Vec<String>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.lost.is_empty() && self.removed.is_empty() && self.repaired.is_empty() && self.unreachable_hosts.is_empty()
    }
}

pub async fn run_once(st: &AppState) -> Result<Report> {
    let mut report = Report::default();
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    let running = db::deployments_in_status(&st.db, &[S::Running]).await?;
    let databases = db::vm_services(&st.db).await?;

    for host in hosts {
        let vms = match hostagent::list_vms(&st.http, &host.agent_url).await {
            Ok(vms) => vms,
            Err(e) => {
                tracing::warn!(host = %host.name, error = %format!("{e:#}"), "host agent unreachable; skipping");
                report.unreachable_hosts.push(host.name.clone());
                continue;
            }
        };
        db::touch_host(&st.db, &host.name).await?;
        let live: HashMap<&str, &proto::VmInfo> = vms.iter().map(|v| (v.id.as_str(), v)).collect();

        for d in running.iter().filter(|d| d.host.as_deref() == Some(host.name.as_str())) {
            let problem = match live.get(d.id.as_str()) {
                None => Some(format!("VM is no longer on host {}", host.name)),
                Some(vm) if vm.state == "exited" => {
                    Some("VM exited (the app or the guest stopped); see `ca logs`".to_string())
                }
                Some(_) => None,
            };
            if let Some(problem) = problem {
                if db::fail_deployment(&st.db, &d.id, &[S::Running], &problem, error_code::VM_LOST).await? {
                    db::clear_current_if(&st.db, &d.project, &d.id).await?;
                    tracing::warn!(deployment = %d.id, %problem, "deployment lost");
                    report.lost.push(d.id.clone());
                }
            }
        }

        for row in databases.iter().filter(|r| r.host.as_deref() == Some(host.name.as_str())) {
            let Some(vm_id) = &row.vm_id else { continue };
            if live.contains_key(vm_id.as_str()) {
                continue;
            }
            match dbvm::repair(st, row, &host).await {
                Ok(true) => report.repaired.push(vm_id.clone()),
                Ok(false) => {}
                Err(e) => tracing::warn!(vm = %vm_id, error = %format!("{e:#}"), "could not create the database VM again"),
            }
        }

        let ids: Vec<String> = vms.iter().map(|v| v.id.clone()).collect();
        let ours = db::classify_vm_ids(&st.db, &ids).await?;
        let is_database = |id: &str| databases.iter().any(|r| r.vm_id.as_deref() == Some(id));
        let mut slots_in_use = vms.len() as u32;
        for vm in &vms {
            if is_database(&vm.id) {
                continue;
            }
            match ours.get(&vm.id) {
                None => report.unknown.push(vm.id.clone()),
                Some((status, is_latest)) => {
                    let leftover = matches!(status, S::Stopped | S::Cancelled) || (*status == S::Failed && !is_latest);
                    if !leftover {
                        continue;
                    }
                    match hostagent::delete_vm(&st.http, &host.agent_url, &vm.id).await {
                        Ok(()) => {
                            tracing::info!(vm = %vm.id, ?status, "removed leftover VM");
                            report.removed.push(vm.id.clone());
                            slots_in_use -= 1;
                        }
                        Err(e) => tracing::warn!(vm = %vm.id, error = %format!("{e:#}"), "could not remove leftover VM"),
                    }
                }
            }
        }
        st.scheduler.lock().await.set_running(&host.name, slots_in_use);
    }
    Ok(report)
}

pub fn spawn_loop(st: &AppState) -> JoinHandle<()> {
    let st = st.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(st.cfg.reconcile_interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await; // the first tick is immediate; start() already reconciled once
        loop {
            tick.tick().await;
            match run_once(&st).await {
                Ok(r) if !r.is_empty() => tracing::info!(report = ?r, "reconciled"),
                Ok(_) => {}
                Err(e) => tracing::error!(error = %format!("{e:#}"), "reconcile failed"),
            }
        }
    })
}
