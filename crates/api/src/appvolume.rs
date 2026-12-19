//! App volumes: a persistent disk for the project's own app (uploads, SQLite, ...), mounted at a
//! path of its choice, e.g. `/data`. Everything else in an app VM is replaced on every deploy.
//!
//! At most one per project, named `<project>-data`. Like a database's, its data is kept when the
//! volume or the project is removed, unless asked otherwise.

use anyhow::Result;
use proto::{AppVolumeInfo, VolumeRequest};
use scheduler::Host;
use services::vm::app_volume_id;

use crate::db::{self, AppVolumeRow};
use crate::{deploy, hostagent, AppState};

/// Directories the guest itself needs; mounting a disk over them would hide their content.
const RESERVED: [&str; 16] = [
    "/app", "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/opt", "/proc", "/root", "/run", "/sbin", "/sys", "/tmp",
    "/usr", "/var",
];

/// The mount point without a trailing `/`. The host agent checks it too, but only at deploy time.
pub fn check_mount(mount: &str) -> std::result::Result<String, String> {
    let m = mount.trim_end_matches('/');
    let plain = m.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c));
    if !m.starts_with('/') || m.len() > 200 || !plain || m.contains("//") || m.split('/').any(|p| p == "." || p == "..") {
        return Err(format!("invalid mount point {mount:?}; use an absolute path like /data"));
    }
    if RESERVED.contains(&m) {
        return Err(format!("{m} is used by the system; mount the volume elsewhere, e.g. /data or {m}/data"));
    }
    Ok(m.to_string())
}

pub async fn put(st: &AppState, project: &str, mount: &str, size_mib: u32, host: &Host) -> Result<AppVolumeRow> {
    let volume = app_volume_id(project);
    let agent = &host.agent_url;
    let mut info = hostagent::create_volume(&st.http, agent, &VolumeRequest { id: volume.clone(), size_mib }).await?;
    if info.size_mib < size_mib {
        info = hostagent::resize_volume(&st.http, agent, &volume, size_mib).await?;
    }
    let row = AppVolumeRow {
        project: project.into(),
        volume,
        mount: mount.into(),
        size_mib: info.size_mib as i32,
        host: host.name.clone(),
    };
    db::put_app_volume(&st.db, &row).await?;
    Ok(row)
}

/// Grows it; a running app is restarted for it.
pub async fn resize(st: &AppState, row: &AppVolumeRow, size_mib: u32) -> Result<()> {
    let agent = deploy::agent_url_for(st, Some(&row.host)).await;
    let info = hostagent::resize_volume(&st.http, &agent, &row.volume, size_mib).await?;
    db::set_app_volume_size(&st.db, &row.project, info.size_mib).await
}

/// The VM that has the project's volume now. Also finds a volume kept by an earlier removal.
pub async fn attached_to(st: &AppState, project: &str) -> Result<Option<String>> {
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    for host in hosts {
        let info = hostagent::get_volume(&st.http, &host.agent_url, &app_volume_id(project)).await?;
        if let Some(vm) = info.and_then(|v| v.attached_to) {
            return Ok(Some(vm));
        }
    }
    Ok(None)
}

/// Deletes the volume by name, so also one kept by an earlier removal. False: there was none.
pub async fn delete_data(st: &AppState, project: &str) -> Result<bool> {
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    let mut found = false;
    for host in hosts {
        found |= hostagent::delete_volume(&st.http, &host.agent_url, &app_volume_id(project)).await?;
    }
    if found {
        tracing::info!(project, "app volume deleted");
    }
    Ok(found)
}

pub async fn info(st: &AppState, row: &AppVolumeRow) -> AppVolumeInfo {
    let agent = deploy::agent_url_for(st, Some(&row.host)).await;
    let live = hostagent::get_volume(&st.http, &agent, &row.volume).await.ok().flatten();
    AppVolumeInfo {
        volume: row.volume.clone(),
        mount: row.mount.clone(),
        size_mib: row.size_mib as u32,
        host: row.host.clone(),
        attached_to: live.and_then(|v| v.attached_to),
    }
}

#[cfg(test)]
mod tests {
    use super::check_mount;

    #[test]
    fn mount_points() {
        assert_eq!(check_mount("/data/").unwrap(), "/data");
        assert_eq!(check_mount("/app/uploads").unwrap(), "/app/uploads");
        for bad in ["", "/", "data", "/etc", "/var/", "/a/../etc", "/a b", "//etc", "/a;b"] {
            assert!(check_mount(bad).is_err(), "{bad}");
        }
    }
}
