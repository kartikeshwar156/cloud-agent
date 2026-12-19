use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};

use crate::client::Client;
use crate::models::*;

/// Same boot args as your manual script.
pub const DEFAULT_BOOT_ARGS: &str = "console=ttyS0 reboot=k panic=1";

#[derive(Debug, Clone)]
pub struct VmSpec {
    pub firecracker_bin: PathBuf,
    /// Per-VM directory holding the API socket, console log and snapshots.
    pub work_dir: PathBuf,
    pub kernel: PathBuf,
    /// Must be a per-VM copy: the guest writes to it.
    pub rootfs: PathBuf,
    pub boot_args: String,
    pub vcpus: u8,
    pub mem_mib: u32,
    pub net: Option<NetSpec>,
    /// More disks (volumes), attached after the root disk in this order: `/dev/vdb`, `/dev/vdc`, ...
    /// Mount them by filesystem UUID; device names are not a stable contract.
    pub drives: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct NetSpec {
    pub tap_name: String,
    pub guest_mac: String,
}

/// A booted Firecracker process. Dropping it kills the VM.
pub struct RunningVm {
    child: Child,
    client: Client,
    work_dir: PathBuf,
}

impl RunningVm {
    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Serial console output of the guest (kernel + systemd + the app's stdout).
    pub fn console_log(&self) -> PathBuf {
        self.work_dir.join("console.log")
    }

    pub fn has_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// Waits for the Firecracker process to exit, which it does when the guest reboots
    /// (`reboot=k` in the boot args). Returns false if it is still running after `timeout`.
    pub async fn wait_exit(&mut self, timeout: Duration) -> bool {
        tokio::time::timeout(timeout, self.child.wait()).await.is_ok()
    }

    pub async fn pause(&self) -> Result<()> {
        self.client
            .patch("/vm", &VmState { state: VmStateKind::Paused })
            .await
    }

    pub async fn resume(&self) -> Result<()> {
        self.client
            .patch("/vm", &VmState { state: VmStateKind::Resumed })
            .await
    }

    /// Full snapshot into the work dir; the VM keeps running afterwards.
    /// Firecracker resolves these paths itself, so they must be absolute or relative to its cwd.
    pub async fn snapshot(&self) -> Result<(PathBuf, PathBuf)> {
        let snapshot_path = self.work_dir.join("snapshot.vmstate");
        let mem_file_path = self.work_dir.join("snapshot.mem");
        self.pause().await?;
        let result = self
            .client
            .put(
                "/snapshot/create",
                &SnapshotCreate {
                    snapshot_type: SnapshotType::Full,
                    snapshot_path: path_str(&snapshot_path),
                    mem_file_path: path_str(&mem_file_path),
                },
            )
            .await;
        self.resume().await?;
        result?;
        Ok((snapshot_path, mem_file_path))
    }

    pub async fn shutdown(mut self) -> Result<()> {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
        Ok(())
    }

    /// Asks the guest to shut down (Ctrl-Alt-Del: systemd stops every service, then reboots,
    /// which ends the VM with `reboot=k`), waits up to `grace`, then kills it. For databases,
    /// so they flush and close their files.
    pub async fn stop(mut self, grace: Duration) -> Result<()> {
        if !self.has_exited() {
            let asked = self
                .client
                .put("/actions", &InstanceAction { action_type: ActionType::SendCtrlAltDel })
                .await;
            if asked.is_ok() && self.wait_exit(grace).await {
                return Ok(());
            }
            tracing::warn!(work_dir = %self.work_dir.display(), "guest did not shut down in time; killing it");
        }
        self.shutdown().await
    }
}

/// Start `firecracker --api-sock ...`, configure it through the API and boot the guest.
/// The order mirrors your curl script: machine config, boot source, rootfs, network, start.
pub async fn spawn_and_boot(spec: &VmSpec) -> Result<RunningVm> {
    tokio::fs::create_dir_all(&spec.work_dir).await?;
    let socket = spec.work_dir.join("firecracker.sock");
    let _ = tokio::fs::remove_file(&socket).await;

    let console = std::fs::File::create(spec.work_dir.join("console.log"))?;
    let console_err = console.try_clone()?;

    let child = Command::new(&spec.firecracker_bin)
        .arg("--api-sock")
        .arg(&socket)
        .current_dir(&spec.work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(console))
        .stderr(Stdio::from(console_err))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("starting {}", spec.firecracker_bin.display()))?;

    // From here on, an early return drops `vm`, which kills the Firecracker process.
    let vm = RunningVm {
        child,
        client: Client::new(&socket),
        work_dir: spec.work_dir.clone(),
    };

    wait_for_socket(&socket, Duration::from_secs(3)).await?;
    let api = vm.client();

    api.put(
        "/machine-config",
        &MachineConfig {
            vcpu_count: spec.vcpus,
            mem_size_mib: spec.mem_mib,
        },
    )
    .await?;

    api.put(
        "/boot-source",
        &BootSource {
            kernel_image_path: path_str(&spec.kernel),
            boot_args: spec.boot_args.clone(),
        },
    )
    .await?;

    api.put(
        "/drives/rootfs",
        &Drive {
            drive_id: "rootfs".into(),
            path_on_host: path_str(&spec.rootfs),
            is_root_device: true,
            is_read_only: false,
        },
    )
    .await?;

    for (i, drive) in spec.drives.iter().enumerate() {
        let id = format!("vol{}", i + 1);
        api.put(
            &format!("/drives/{id}"),
            &Drive {
                drive_id: id.clone(),
                path_on_host: path_str(drive),
                is_root_device: false,
                is_read_only: false,
            },
        )
        .await?;
    }

    if let Some(net) = &spec.net {
        api.put(
            "/network-interfaces/eth0",
            &NetworkInterface {
                iface_id: "eth0".into(),
                guest_mac: net.guest_mac.clone(),
                host_dev_name: net.tap_name.clone(),
            },
        )
        .await?;
    }

    api.put(
        "/actions",
        &InstanceAction {
            action_type: ActionType::InstanceStart,
        },
    )
    .await?;

    tracing::info!(work_dir = %spec.work_dir.display(), pid = ?vm.pid(), "microVM started");
    Ok(vm)
}

async fn wait_for_socket(socket: &Path, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        if UnixStream::connect(socket).await.is_ok() {
            return Ok(());
        }
        if start.elapsed() > timeout {
            bail!(
                "firecracker API socket {} did not appear within {:?}",
                socket.display(),
                timeout
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
