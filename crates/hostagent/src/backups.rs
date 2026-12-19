//! Backups: whole copies of a volume, `<backups_dir>/<id>.ext4` + `<id>.json` (written last, so
//! a disk without one is half-made and is ignored, then removed on start).
//!
//! The copy is taken while the VM is paused, so it is the disk at one instant: what a database
//! would find after a power cut, which every engine we run recovers from by itself. This works
//! the same for all engines and for app volumes, and needs no dump tool on the host. The copy
//! is then checked with `e2fsck`, which also replays the filesystem journal.
//!
//! This module only handles the files; pausing and stopping VMs is in `state.rs`.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use proto::{BackupInfo, VolumeInfo};

use crate::volumes::{check_fs, copy_disk, unix_now};

#[derive(Debug, Clone)]
pub struct Backups {
    dir: PathBuf,
}

impl Backups {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.ext4"))
    }

    fn partial(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.ext4.partial"))
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Step 1, as short as possible because the VM is paused: copy the disk.
    pub async fn copy(&self, id: &str, volume: &VolumeInfo) -> Result<()> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let partial = self.partial(id);
        if let Err(e) = copy_disk(volume.path.as_ref(), &partial).await {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(e.context(format!("copying volume {}", volume.id)));
        }
        Ok(())
    }

    /// Step 2, with the VM running again: check the copy and make it a backup.
    pub async fn finish(&self, id: &str, volume: &VolumeInfo, reason: &str, paused_ms: u64) -> Result<BackupInfo> {
        let partial = self.partial(id);
        if let Err(e) = check_fs(&partial).await {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(e.context(format!("the copy of volume {} is not usable", volume.id)));
        }
        tokio::fs::rename(&partial, self.path(id)).await?;
        let stored_bytes = {
            use std::os::unix::fs::MetadataExt;
            tokio::fs::metadata(self.path(id)).await?.blocks() * 512
        };
        let info = BackupInfo {
            id: id.to_string(),
            volume: volume.id.clone(),
            reason: reason.to_string(),
            size_mib: volume.size_mib,
            stored_bytes,
            paused_ms,
            created_at_unix: unix_now(),
            uuid: volume.uuid.clone(),
        };
        tokio::fs::write(self.meta_path(id), serde_json::to_vec_pretty(&info)?).await?;
        tracing::info!(backup = id, reason, stored_mib = stored_bytes / 1024 / 1024, paused_ms, "backup made");
        Ok(info)
    }

    pub async fn get(&self, id: &str) -> Result<Option<BackupInfo>> {
        let bytes = match tokio::fs::read(self.meta_path(id)).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let info: BackupInfo = serde_json::from_slice(&bytes).with_context(|| format!("reading backup {id}"))?;
        if !self.path(id).is_file() {
            bail!("backup {id}: {} is missing", self.path(id).display());
        }
        Ok(Some(info))
    }

    /// Newest first.
    pub async fn list(&self) -> Result<Vec<BackupInfo>> {
        let mut out = Vec::new();
        let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await else { return Ok(out) };
        while let Some(e) = entries.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else { continue };
            match self.get(id).await {
                Ok(Some(b)) => out.push(b),
                Ok(None) => {}
                Err(e) => tracing::warn!(backup = id, error = %format!("{e:#}"), "unreadable backup"),
            }
        }
        out.sort_by(|a, b| b.created_at_unix.cmp(&a.created_at_unix).then(b.id.cmp(&a.id)));
        Ok(out)
    }

    /// False: there was no such backup.
    pub async fn delete(&self, id: &str) -> Result<bool> {
        let meta = tokio::fs::remove_file(self.meta_path(id)).await.is_ok();
        let disk = tokio::fs::remove_file(self.path(id)).await.is_ok();
        if meta || disk {
            tracing::info!(backup = id, "backup deleted");
        }
        Ok(meta || disk)
    }

    /// On start: copies a crash left unfinished.
    pub async fn clean_partial(&self) {
        let Ok(mut entries) = tokio::fs::read_dir(&self.dir).await else { return };
        while let Ok(Some(e)) = entries.next_entry().await {
            if e.file_name().to_string_lossy().ends_with(".ext4.partial") {
                let _ = tokio::fs::remove_file(e.path()).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumes::Volumes;
    use std::path::Path;
    use tokio::process::Command;

    async fn debugfs(disk: &Path, cmd: &str) -> String {
        let out = Command::new("/usr/sbin/debugfs").args(["-w", "-R", cmd]).arg(disk).output().await.unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Real disks, no VM: back up, change the data, restore, grow.
    #[tokio::test]
    async fn a_volume_is_restored_from_its_backup_and_never_shrinks() {
        let dir = std::env::temp_dir().join(format!("ca-test-backups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let volumes = Volumes::new(dir.join("volumes"));
        let backups = Backups::new(dir.join("backups"));
        let (vol, _) = volumes.create("shop-postgres", 64).await.unwrap();
        let disk = volumes.path("shop-postgres");
        debugfs(&disk, "mkdir before").await;

        backups.copy("shop-postgres-1", &vol).await.unwrap();
        assert!(backups.list().await.unwrap().is_empty(), "not a backup until it is checked");
        let b = backups.finish("shop-postgres-1", &vol, "manual", 12).await.unwrap();
        assert!(b.stored_bytes < 64 * 1024 * 1024 / 2, "holes are kept: {}", b.stored_bytes);

        debugfs(&disk, "mkdir after").await;
        let grown = volumes.resize("shop-postgres", 128).await.unwrap();
        assert_eq!(grown.size_mib, 128);
        assert!(volumes.resize("shop-postgres", 64).await.is_err(), "volumes only grow");

        let r = volumes.replace("shop-postgres", &backups.path(&b.id), b.size_mib, &b.uuid).await.unwrap();
        assert_eq!((r.size_mib, &r.uuid), (128, &vol.uuid), "keeps its larger size");
        let ls = debugfs(&disk, "ls -p /").await;
        assert!(ls.contains("/before/") && !ls.contains("/after/"), "{ls}");
        check_fs(&disk).await.unwrap();

        // A deleted volume comes back from its backup, with the UUID VMs mount it by.
        volumes.delete("shop-postgres").await.unwrap();
        let r = volumes.replace("shop-postgres", &backups.path(&b.id), b.size_mib, &b.uuid).await.unwrap();
        assert_eq!((r.size_mib, &r.uuid), (64, &vol.uuid));

        assert!(backups.delete(&b.id).await.unwrap());
        assert!(!backups.delete(&b.id).await.unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
