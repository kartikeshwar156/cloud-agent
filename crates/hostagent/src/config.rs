use std::path::PathBuf;

use anyhow::{bail, Result};

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub firecracker_bin: PathBuf,
    pub kernel: PathBuf,
    /// Read-only template; every VM gets its own copy.
    pub base_rootfs: PathBuf,
    pub work_dir: PathBuf,
    /// Runtime images (`<name>.ext4`, made by `images/build-runtime.sh`). Env `CA_IMAGES_DIR`.
    pub images_dir: PathBuf,
    /// Finished builds (`<build id>.ext4`) waiting to be booted. Env `CA_ARTIFACTS_DIR`.
    /// Best on the same filesystem as `work_dir`: booting moves the artifact there.
    pub artifacts_dir: PathBuf,
    pub guest_agent_bin: Option<PathBuf>,
    pub boot_args: String,
    pub nameserver: String,
    /// Host ports VMs are firewalled from (host agent, control plane).
    pub protected_ports: Vec<u16>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let required = |k: &str| -> Result<PathBuf> {
            let Some(v) = var(k) else {
                bail!("{k} is not set (see scripts/dev-hostagent.sh)");
            };
            let p = PathBuf::from(v);
            if !p.exists() {
                bail!("{k}={} does not exist", p.display());
            }
            Ok(p)
        };

        let listen = var("CA_HOSTAGENT_LISTEN").unwrap_or_else(|| "127.0.0.1:7070".into());
        let mut protected_ports = vec![8080];
        if let Some(port) = listen.rsplit(':').next().and_then(|p| p.parse().ok()) {
            protected_ports.push(port);
        }

        let work_dir = var("CA_WORK_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/cloud-agent/vms"));
        let state_dir = work_dir.parent().unwrap_or(&work_dir).to_path_buf();

        Ok(Self {
            firecracker_bin: required("CA_FIRECRACKER_BIN")?,
            kernel: required("CA_KERNEL")?,
            base_rootfs: required("CA_BASE_ROOTFS")?,
            images_dir: var("CA_IMAGES_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/var/lib/cloud-agent/images")),
            artifacts_dir: var("CA_ARTIFACTS_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| state_dir.join("artifacts")),
            work_dir,
            guest_agent_bin: var("CA_GUEST_AGENT_BIN").map(PathBuf::from),
            boot_args: var("CA_BOOT_ARGS")
                .unwrap_or_else(|| firecracker::DEFAULT_BOOT_ARGS.to_string()),
            nameserver: var("CA_GUEST_NAMESERVER").unwrap_or_else(|| "1.1.1.1".into()),
            listen,
            protected_ports,
        })
    }
}
