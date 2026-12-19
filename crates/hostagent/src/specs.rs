//! Saved specs of durable VMs: `<specs_dir>/<id>.json` holds the create request and the network
//! index. Written when a durable VM has booted, removed by `DELETE /vms/{id}`; on start the
//! host agent boots every saved VM again, on the same index (so the same IP).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use proto::CreateVmRequest;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSpec {
    pub req: CreateVmRequest,
    pub index: u8,
    #[serde(default)]
    pub restarts: u32,
}

fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

pub async fn save(dir: &Path, spec: &SavedSpec) -> Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    // Write and rename, so a crash never leaves half a file.
    let tmp = dir.join(format!(".{}.json.tmp", spec.req.id));
    tokio::fs::write(&tmp, serde_json::to_vec_pretty(spec)?).await?;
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
        save(&dir, &SavedSpec { req, index: 7, restarts: 2 }).await.unwrap();
        tokio::fs::write(dir.join("garbage.json"), "{").await.unwrap();

        let all = load_all(&dir).await.unwrap();
        assert_eq!(all.len(), 1, "the unreadable file is skipped");
        assert_eq!((all[0].index, all[0].restarts), (7, 2));
        assert!(all[0].req.durable);
        assert_eq!(all[0].req.volumes[0].mount, "/var/lib/ca-data");

        remove(&dir, "shop-postgres").await;
        tokio::fs::remove_file(dir.join("garbage.json")).await.unwrap();
        assert!(load_all(&dir).await.unwrap().is_empty());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
