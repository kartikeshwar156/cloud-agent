use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use firecracker::{NetSpec, RunningVm, VmSpec};
use network::TapConfig;
use proto::{CreateVmRequest, VmInfo, HOST_GATEWAY_PLACEHOLDER};
use tokio::sync::Mutex;

use crate::config::Config;

pub struct VmEntry {
    pub info: VmInfo,
    pub vm: RunningVm,
}

#[derive(Default)]
pub struct Inner {
    pub vms: HashMap<String, VmEntry>,
    /// Network indexes (1..=254) in use, including VMs that are still booting.
    pub used_indexes: HashSet<u8>,
    /// IDs of VMs that are still booting, so the same ID can't be created twice at once.
    pub booting: HashSet<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub inner: Arc<Mutex<Inner>>,
}

impl AppState {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg: Arc::new(cfg),
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    /// Tap device, rootfs copy, bake, boot. On error the caller releases the index.
    pub async fn boot(&self, req: &CreateVmRequest, index: u8) -> Result<VmEntry> {
        let cfg = &self.cfg;
        let tap = TapConfig::for_index(index);
        let work_dir = cfg.work_dir.join(&req.id);
        let _ = tokio::fs::remove_dir_all(&work_dir).await;
        tokio::fs::create_dir_all(&work_dir).await?;

        network::create_tap(&tap).await?;

        let gateway = tap.host_ip.to_string();
        let env: BTreeMap<String, String> = req
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.replace(HOST_GATEWAY_PLACEHOLDER, &gateway)))
            .chain(req.port.map(|p| ("PORT".to_string(), p.to_string())))
            .collect();

        let rootfs = work_dir.join("rootfs.ext4");
        builder::bake(&builder::BakeSpec {
            base_rootfs: &cfg.base_rootfs,
            out_rootfs: &rootfs,
            app_dir: req.app_dir.as_deref().map(Path::new),
            start_command: req.start_command.as_deref(),
            env: &env,
            gateway: tap.host_ip,
            nameserver: &cfg.nameserver,
            guest_agent_bin: cfg.guest_agent_bin.as_deref(),
        })
        .await?;

        let vm = firecracker::spawn_and_boot(&VmSpec {
            firecracker_bin: cfg.firecracker_bin.clone(),
            work_dir: work_dir.clone(),
            kernel: cfg.kernel.clone(),
            rootfs,
            boot_args: cfg.boot_args.clone(),
            vcpus: req.vcpus,
            mem_mib: req.mem_mib,
            net: Some(NetSpec {
                tap_name: tap.tap_name.clone(),
                guest_mac: tap.guest_mac.clone(),
            }),
        })
        .await?;

        let info = VmInfo {
            id: req.id.clone(),
            index,
            tap: tap.tap_name,
            host_ip: gateway,
            guest_ip: tap.guest_ip.to_string(),
            guest_mac: tap.guest_mac,
            port: req.port,
            pid: vm.pid(),
            state: "running".into(),
            work_dir: work_dir.to_string_lossy().into_owned(),
        };
        Ok(VmEntry { info, vm })
    }

    /// Kill the VM, remove its tap device and its files.
    pub async fn destroy(&self, entry: VmEntry) {
        let VmEntry { info, vm } = entry;
        let _ = vm.shutdown().await;
        if let Err(e) = network::delete_tap(&info.tap).await {
            tracing::warn!(tap = %info.tap, error = %e, "could not delete tap");
        }
        let _ = tokio::fs::remove_dir_all(&info.work_dir).await;
        tracing::info!(id = %info.id, "VM destroyed");
    }

    pub async fn shutdown_all(&self) {
        let entries: Vec<VmEntry> = {
            let mut inner = self.inner.lock().await;
            inner.used_indexes.clear();
            inner.vms.drain().map(|(_, e)| e).collect()
        };
        for entry in entries {
            self.destroy(entry).await;
        }
    }
}
