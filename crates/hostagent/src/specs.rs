//! Saved VMs: `<specs_dir>/<id>.json` holds the create request, the network index and the
//! Firecracker process. Written when a VM has booted or was stopped, removed first thing by
//! `DELETE /vms/{id}`. On start the host agent takes over every saved VM that still runs and
//! boots the others again, on the same index (so the same IP).
//!
//! The create request holds the app's passwords, so only root may read these files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use proto::CreateVmRequest;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSpec {
    pub req: CreateVmRequest,
    pub index: u8,
    #[serde(default)]
    pub restarts: u32,
    /// `running`, `paused` (by hand) or `stopped` (by `POST /vms/{id}/stop`: not booted again).
    #[serde(default = "running")]
    pub state: String,
    /// The Firecracker process: its id and start time. None in files from before this was saved.
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub started: Option<u64>,
}

fn running() -> String {
    "running".into()
}

fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

pub async fn save(dir: &Path, spec: &SavedSpec) -> Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    // Write and rename, so a crash never leaves half a file.
    let tmp = dir.join(format!(".{}.json.tmp", spec.req.id));
    let _ = tokio::fs::remove_file(&tmp).await; // it may have other permissions
    let mut f = tokio::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).await?;
    f.write_all(&serde_json::to_vec_pretty(spec)?).await?;
    // On the disk before the rename: a power cut must not leave an empty file.
    f.sync_all().await?;
    tokio::fs::rename(&tmp, path(dir, &spec.req.id)).await?;
    Ok(())
}

pub async fn remove(dir: &Path, id: &str) {
    let _ = tokio::fs::remove_file(path(dir, id)).await;
}

pub async fn load_all(dir: &Path) -> Result<Vec<SavedSpec>> {
    let mut out = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return Ok(out) };
    while let Some(e) = entries.next_entry().await? {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") || name.starts_with('.') {
            continue;
        }
        let text = tokio::fs::read_to_string(e.path()).await?;
        match serde_json::from_str::<SavedSpec>(&text).with_context(|| format!("reading {name}")) {
            Ok(spec) => out.push(spec),
            Err(e) => tracing::error!(error = %format!("{e:#}"), "skipping an unreadable VM spec"),
        }
    }
    out.sort_by_key(|s| s.index);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn specs_round_trip() {
        let dir = std::env::temp_dir().join(format!("ca-specs-test-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        let req: CreateVmRequest = serde_json::from_value(serde_json::json!({
            "id": "shop-postgres", "kind": "service", "image": "postgres18", "port": 5432,
            "durable": true, "volumes": [{"volume": "shop-postgres", "mount": "/var/lib/ca-data"}]
        }))
        .unwrap();
        let spec = SavedSpec { req, index: 7, restarts: 2, state: "running".into(), pid: Some(42), started: Some(99) };
        save(&dir, &spec).await.unwrap();
        save(&dir, &spec).await.unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dir.join("shop-postgres.json")).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600, "it holds passwords");
        tokio::fs::write(dir.join("garbage.json"), "{").await.unwrap();

        let all = load_all(&dir).await.unwrap();
        assert_eq!(all.len(), 1, "the unreadable file is skipped");
        assert_eq!((all[0].index, all[0].restarts), (7, 2));
        assert_eq!((all[0].pid, all[0].started), (Some(42), Some(99)));
        assert!(all[0].req.durable);
        assert_eq!(all[0].req.volumes[0].mount, "/var/lib/ca-data");

        // A file written before round 4: no process and no state.
        let old = serde_json::json!({ "req": all[0].req, "index": 7, "restarts": 2 });
        tokio::fs::write(dir.join("shop-postgres.json"), old.to_string()).await.unwrap();
        let old = load_all(&dir).await.unwrap().remove(0);
        assert_eq!((old.state.as_str(), old.pid, old.started), ("running", None, None));

        remove(&dir, "shop-postgres").await;
        tokio::fs::remove_file(dir.join("garbage.json")).await.unwrap();
        assert!(load_all(&dir).await.unwrap().is_empty());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
