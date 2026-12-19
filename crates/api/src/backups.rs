//! Backups of a project's volumes (its databases and its app volume), by hand, or once a day if switched on.
//!
//! A backup is a copy of the whole volume, made and kept by the host agent; its backup directory
//! is the only record, so there is no table here. Volume names are exact (`shop-postgres`), which
//! is how a project's backups are found, even after the project was deleted.
//!
//! Backups are on the same host as the data: they help against a bad migration or a deleted
//! table, not against a lost disk.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use proto::{BackupInfo, ProjectBackup, RestoreResult};
use services::vm::{app_volume_id, ENGINES};
use tokio::task::JoinHandle;

use crate::{db, dbvm, deploy, hostagent, jobs, AppState};

/// `source` of the app volume's backups; a database's is its service kind.
pub const VOLUME: &str = "volume";
/// Made by a restore. They do not count as the day's backup: the data was about to be replaced.
const PRE_RESTORE: &str = "pre-restore";
const DAILY: &str = "daily";

/// Something that can be backed up now.
#[derive(Debug, Clone)]
pub struct Source {
    pub project: String,
    pub source: String,
    pub host: String,
    pub volume: String,
}

/// Every volume name a project can have, with its source.
fn names(project: &str) -> Vec<(String, String)> {
    let mut out: Vec<_> = ENGINES.iter().map(|e| (e.vm_id(project), db::kind_str(e.kind))).collect();
    out.push((app_volume_id(project), VOLUME.into()));
    out
}

pub async fn sources(st: &AppState, project: &str) -> Result<Vec<Source>> {
    let mut all = all_sources(st).await?;
    all.retain(|s| s.project == project);
    Ok(all)
}

async fn all_sources(st: &AppState) -> Result<Vec<Source>> {
    let mut out = Vec::new();
    for r in db::vm_services(&st.db).await? {
        if let (Some(volume), Some(host)) = (r.volume, r.host) {
            out.push(Source { project: r.project, source: r.kind, host, volume });
        }
    }
    for v in db::app_volumes(&st.db).await? {
        out.push(Source { project: v.project, source: VOLUME.into(), host: v.host, volume: v.volume });
    }
    out.sort_by(|a, b| a.volume.cmp(&b.volume));
    Ok(out)
}

/// Newest first.
pub async fn list(st: &AppState, project: &str) -> Result<Vec<ProjectBackup>> {
    let names: HashMap<String, String> = names(project).into_iter().collect();
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    let mut out = Vec::new();
    for host in hosts {
        for backup in hostagent::list_backups(&st.http, &host.agent_url).await? {
            if let Some(source) = names.get(&backup.volume) {
                out.push(ProjectBackup { source: source.clone(), host: host.name.clone(), backup });
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.backup.created_at_unix)); // stable: keeps each host's order
    Ok(out)
}

pub async fn create(st: &AppState, s: &Source, reason: &str) -> Result<ProjectBackup> {
    let agent = deploy::agent_url_for(st, Some(&s.host)).await;
    let backup = hostagent::create_backup(&st.http, &agent, &s.volume, reason).await?;
    tracing::info!(project = %s.project, backup = %backup.id, reason, "backup made");
    Ok(ProjectBackup { source: s.source.clone(), host: s.host.clone(), backup })
}

pub async fn restore(st: &AppState, project: &str, b: &ProjectBackup) -> Result<RestoreResult> {
    let agent = deploy::agent_url_for(st, Some(&b.host)).await;
    let result = hostagent::restore_backup(&st.http, &agent, &b.backup.id).await?;
    tracing::info!(project, backup = %b.backup.id, "backup restored");

    // The volume may have been made again, with the backup's size.
    let size = hostagent::get_volume(&st.http, &agent, &b.backup.volume).await?.map(|v| v.size_mib);
    if b.source == VOLUME {
        if let Some(size) = size {
            db::set_app_volume_size(&st.db, project, size).await?;
        }
    } else if let Some(kind) = db::parse_kind(&b.source) {
        if let Some(size) = size {
            db::set_service_size(&st.db, project, kind, size).await?;
        }
        if let Some(row) = db::get_service(&st.db, project, kind).await? {
            dbvm::wait_ready_again(st, &row).await?;
        }
    }
    Ok(result)
}

/// Makes the daily backups that are due and deletes expired ones. Returns what it did:
/// (ids made, ids deleted).
pub async fn run_due(st: &AppState) -> Result<(Vec<String>, Vec<String>)> {
    let (mut made, mut deleted) = (Vec::new(), Vec::new());
    let sources = all_sources(st).await?;
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    for host in hosts {
        let agent = &host.agent_url;
        let listed = async {
            anyhow::Ok((hostagent::list_volumes(&st.http, agent).await?, hostagent::list_backups(&st.http, agent).await?))
        };
        let (volumes, mut backups) = match listed.await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(host = %host.name, error = %format!("{e:#}"), "no backups: host agent unreachable");
                continue;
            }
        };
        let now = unix_now();
        for s in sources.iter().filter(|s| s.host == host.name && !st.cfg.backup_interval.is_zero()) {
            let Some(volume) = volumes.iter().find(|v| v.id == s.volume) else { continue };
            let last = backups.iter().filter(|b| b.volume == s.volume && b.reason != PRE_RESTORE).map(|b| b.created_at_unix).max();
            let since = last.unwrap_or(volume.created_at_unix);
            // A deploy may be moving the volume from one VM to another.
            if now.saturating_sub(since) < st.cfg.backup_interval.as_secs() || jobs::has_running(&st.db, &s.project).await? {
                continue;
            }
            match create(st, s, DAILY).await {
                Ok(b) => {
                    made.push(b.backup.id.clone());
                    backups.push(b.backup);
                }
                Err(e) => tracing::error!(volume = %s.volume, error = %format!("{e:#}"), "daily backup failed; trying again later"),
            }
        }
        let exists = |volume: &str| volumes.iter().any(|v| v.id == volume);
        for id in expired(&backups, now, st.cfg.backup_keep_days, exists) {
            match hostagent::delete_backup(&st.http, agent, &id).await {
                Ok(()) => deleted.push(id),
                Err(e) => tracing::warn!(backup = %id, error = %format!("{e:#}"), "could not delete an expired backup"),
            }
        }
    }
    Ok((made, deleted))
}

/// Older than `keep_days`, but not the newest one of a volume that still exists.
fn expired(backups: &[BackupInfo], now: u64, keep_days: u64, exists: impl Fn(&str) -> bool) -> Vec<String> {
    if keep_days == 0 {
        return vec![];
    }
    let newest = |b: &BackupInfo| !backups.iter().any(|o| o.volume == b.volume && (o.created_at_unix, &o.id) > (b.created_at_unix, &b.id));
    backups
        .iter()
        .filter(|b| now.saturating_sub(b.created_at_unix) > keep_days * 86_400)
        .filter(|b| !(exists(&b.volume) && newest(b)))
        .map(|b| b.id.clone())
        .collect()
}

pub fn spawn_loop(st: &AppState) -> Option<JoinHandle<()>> {
    if st.cfg.backup_interval.is_zero() && st.cfg.backup_keep_days == 0 {
        return None;
    }
    let mut every = Duration::from_secs(600);
    if !st.cfg.backup_interval.is_zero() {
        every = every.min(st.cfg.backup_interval);
    }
    let st = st.clone();
    Some(tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tick.tick().await;
            match run_due(&st).await {
                Ok((made, deleted)) if made.is_empty() && deleted.is_empty() => {}
                Ok((made, deleted)) => tracing::info!(?made, ?deleted, "backups"),
                Err(e) => tracing::error!(error = %format!("{e:#}"), "backup check failed"),
            }
        }
    }))
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_backups_expire_but_never_the_newest_of_a_live_volume() {
        let day = 86_400;
        let b = |volume: &str, age_days: u64| BackupInfo {
            id: format!("{volume}-{age_days}"),
            volume: volume.into(),
            reason: DAILY.into(),
            size_mib: 1,
            stored_bytes: 1,
            paused_ms: 0,
            created_at_unix: 100 * day - age_days * day,
            uuid: String::new(),
        };
        let all = [b("live", 1), b("live", 8), b("idle", 30), b("idle", 40), b("gone", 2), b("gone", 9)];
        let exists = |v: &str| v != "gone";
        assert_eq!(expired(&all, 100 * day, 7, exists), ["live-8", "idle-40", "gone-9"]);
        assert!(expired(&all, 100 * day, 0, exists).is_empty(), "0 keeps everything");
        assert_eq!(names("shop").last().unwrap().0, "shop-data");
    }
}
