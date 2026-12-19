//! Volumes: persistent disks for database VMs. Each is a sparse ext4 file `<dir>/<id>.ext4`
//! (it only uses the space it fills) and `<dir>/<id>.json` with its size and filesystem UUID.
//! The JSON is written last, so a disk without one is half-made and is made again.
//!
//! A VM mounts a volume by UUID. Volumes are never deleted with a VM, only by
//! `DELETE /volumes/{id}`.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use proto::VolumeInfo;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

pub const MIN_MIB: u32 = 64;
pub const MAX_MIB: u32 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    id: String,
    size_mib: u32,
    uuid: String,
    created_at_unix: u64,
}

#[derive(Debug, Clone)]
pub struct Volumes {
    dir: PathBuf,
}

impl Volumes {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.ext4"))
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub async fn get(&self, id: &str) -> Result<Option<VolumeInfo>> {
        let text = match tokio::fs::read_to_string(self.meta_path(id)).await {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let meta: Meta = serde_json::from_str(&text).with_context(|| format!("reading volume {id}"))?;
        if !self.path(id).is_file() {
            bail!("volume {id}: {} is missing (its data is gone)", self.path(id).display());
        }
        Ok(Some(self.info(meta)))
    }

    fn info(&self, meta: Meta) -> VolumeInfo {
        VolumeInfo {
            path: self.path(&meta.id).to_string_lossy().into_owned(),
            id: meta.id,
            size_mib: meta.size_mib,
            uuid: meta.uuid,
            attached_to: None,
            created_at_unix: meta.created_at_unix,
        }
    }

    /// Creates the volume, or returns the existing one unchanged. `bool`: it was created now.
    pub async fn create(&self, id: &str, size_mib: u32) -> Result<(VolumeInfo, bool)> {
        if let Some(existing) = self.get(id).await? {
            return Ok((existing, false));
        }
        if !(MIN_MIB..=MAX_MIB).contains(&size_mib) {
            bail!("size_mib must be {MIN_MIB}..={MAX_MIB}");
        }
        tokio::fs::create_dir_all(&self.dir).await?;
        let path = self.path(id);
        let file = tokio::fs::File::create(&path).await?;
        file.set_len(u64::from(size_mib) * 1024 * 1024).await?;
        drop(file);
        let uuid = new_uuid().await?;
        // -m 0: no blocks reserved for root (the database runs as its own user or as root anyway).
        let out = Command::new("mkfs.ext4")
            .args(["-q", "-F", "-m", "0", "-U", &uuid])
            .arg(&path)
            .output()
            .await
            .context("running mkfs.ext4 (install e2fsprogs)")?;
        if !out.status.success() {
            let _ = tokio::fs::remove_file(&path).await;
            bail!("mkfs.ext4 failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        let meta = Meta { id: id.to_string(), size_mib, uuid, created_at_unix: unix_now() };
        tokio::fs::write(self.meta_path(id), serde_json::to_vec_pretty(&meta)?).await?;
        tracing::info!(volume = id, size_mib, "volume created");
        Ok((self.info(meta), true))
    }

    pub async fn list(&self) -> Result<Vec<VolumeInfo>> {
        let mut out = Vec::new();
        let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await else { return Ok(out) };
        while let Some(e) = entries.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".json") {
                match self.get(id).await {
                    Ok(Some(v)) => out.push(v),
                    Ok(None) => {}
                    Err(e) => tracing::warn!(volume = id, error = %format!("{e:#}"), "unreadable volume"),
                }
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    /// Deletes the disk and its metadata. False: there was no such volume.
    pub async fn delete(&self, id: &str) -> Result<bool> {
        let existed = tokio::fs::remove_file(self.meta_path(id)).await.is_ok();
        let disk = tokio::fs::remove_file(self.path(id)).await.is_ok();
        if existed || disk {
            tracing::info!(volume = id, "volume deleted");
        }
        Ok(existed || disk)
    }
}

async fn new_uuid() -> Result<String> {
    let uuid = tokio::fs::read_to_string("/proc/sys/kernel/random/uuid").await?;
    Ok(uuid.trim().to_string())
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
