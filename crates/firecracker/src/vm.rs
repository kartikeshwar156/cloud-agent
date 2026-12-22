use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tokio::net::UnixStream;
use tokio::process::Command;

use crate::client::Client;
use crate::models::*;
use crate::process::{Adopted, Process};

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

/// A booted Firecracker process. Dropping it kills the VM, until [`RunningVm::keep`].
pub struct RunningVm {
    process: Process,
    client: Client,
    work_dir: PathBuf,
    /// It outlives this process: a later host agent takes it over with [`adopt`].
    kept: bool,
}

impl Drop for RunningVm {
    fn drop(&mut self) {
        if !self.kept {
            self.process.kill();
        }
    }
}

impl RunningVm {
    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn pid(&self) -> Option<u32> {
        self.process.pid()
    }

    /// Serial console output of the guest (kernel + systemd + the app's stdout).
    pub fn console_log(&self) -> PathBuf {
        self.work_dir.join("console.log")
    }

    pub fn has_exited(&mut self) -> bool {
        self.process.has_exited()
    }

    /// Waits for the Firecracker process to exit, which it does when the guest reboots
    /// (`reboot=k` in the boot args). Returns false if it is still running after `timeout`.
    pub async fn wait_exit(&mut self, timeout: Duration) -> bool {
        tokio::time::timeout(timeout, self.process.wait()).await.is_ok()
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

    /// From now on the VM keeps running when this process ends. To be called once everything
    /// [`adopt`] needs is saved; before that, nobody would find the VM again.
    pub fn keep(&mut self) {
        self.kept = true;
    }

    /// Paused through the API, e.g. for a backup that was cut off.
    pub async fn is_paused(&self) -> Result<bool> {
        let info = tokio::time::timeout(Duration::from_secs(5), self.client.get("/"))
            .await
            .context("firecracker does not answer")??;
        Ok(info["state"] == "Paused")
    }

    /// Kills the process without waiting for it.
    pub fn kill(&mut self) {
        self.process.kill();
    }

    pub async fn shutdown(mut self) -> Result<()> {
        self.process.kill();
        self.process.wait().await;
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
            match asked {
                Err(e) if self.has_exited() => {
                    tracing::warn!(work_dir = %self.work_dir.display(), error = %format!("{e:#}"), "firecracker had already exited; the guest was not shut down cleanly");
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(work_dir = %self.work_dir.display(), error = %format!("{e:#}"), "could not ask the guest to shut down; killing it");
                }
                Ok(()) if self.wait_exit(grace).await => {
                    tracing::info!(work_dir = %self.work_dir.display(), "guest shut down cleanly");
                    return Ok(());
                }
                Ok(()) => {
                    tracing::warn!(work_dir = %self.work_dir.display(), grace_secs = grace.as_secs(), "guest did not shut down in time; killing it");
                }
            }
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

    let mut command = Command::new(&spec.firecracker_bin);
    command
        .arg("--api-sock")
        .arg(&socket)
        .current_dir(&spec.work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(console))
        .stderr(Stdio::from(console_err))
        .kill_on_drop(false);
    // Its own session: neither Ctrl-C in the host agent's terminal nor closing that terminal
    // reaches the VM, which lives on without the host agent.
    // SAFETY: setsid is async-signal-safe, and the closure touches no memory of the parent.
    unsafe {
        command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
    let child = command.spawn().with_context(|| format!("starting {}", spec.firecracker_bin.display()))?;

    // From here on, an early return drops `vm`, which kills the Firecracker process.
    let vm = RunningVm {
        process: Process::Child(child),
        client: Client::new(&socket),
        work_dir: spec.work_dir.clone(),
        kept: false,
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

/// Takes over a VM that an earlier host agent started and left running: its process id and
/// start time ([`crate::start_time`]) as saved then. Err: that process is gone, or is not this VM.
pub fn adopt(work_dir: &Path, pid: u32, started: u64) -> Result<RunningVm> {
    let process = Adopted::open(pid, started)?;
    let socket = work_dir.join("firecracker.sock");
    if api_socket_of(pid).as_deref() != Some(socket.as_path()) {
        bail!("process {pid} is not the VM in {}", work_dir.display());
    }
    Ok(RunningVm {
        process: Process::Adopted(process),
        client: Client::new(socket),
        work_dir: work_dir.to_path_buf(),
        kept: true,
    })
}

/// Firecracker processes whose API socket is under `root`, left running by an earlier host
/// agent: (pid, socket). Those that are saved are taken over with [`adopt`], not stopped.
pub fn find_orphans(root: &Path) -> Vec<(u32, PathBuf)> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    let me = std::process::id();
    let mut found = Vec::new();
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if pid == me {
            continue;
        }
        if let Some(socket) = api_socket_of(pid).filter(|s| s.starts_with(root)) {
            found.push((pid, socket));
        }
    }
    found
}

/// The `--api-sock` argument of a running Firecracker process.
fn api_socket_of(pid: u32) -> Option<PathBuf> {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    api_socket_in(&cmdline)
}

fn api_socket_in(cmdline: &[u8]) -> Option<PathBuf> {
    let args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
    let exe = Path::new(std::str::from_utf8(args.first()?).ok()?);
    if !exe.file_name()?.to_str()?.starts_with("firecracker") {
        return None;
    }
    let i = args.iter().position(|a| *a == b"--api-sock")?;
    Some(PathBuf::from(std::str::from_utf8(args.get(i + 1)?).ok()?))
}

/// Stops an orphan the way [`RunningVm::stop`] stops a VM: Ctrl-Alt-Del, up to `grace` to
/// exit, then SIGKILL. True if the guest shut down by itself.
pub async fn stop_orphan(pid: u32, socket: &Path, grace: Duration) -> bool {
    let same = || api_socket_of(pid).as_deref() == Some(socket);
    let asked = Client::new(socket)
        .put("/actions", &InstanceAction { action_type: ActionType::SendCtrlAltDel })
        .await
        .is_ok();
    if asked {
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if !same() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    if same() {
        let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status().await;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_socket_is_read_from_a_firecracker_command_line() {
        let cmd = b"/home/u/fc/firecracker\0--api-sock\0/var/lib/cloud-agent/vms/shop-postgres/firecracker.sock\0";
        assert_eq!(
            api_socket_in(cmd),
            Some(PathBuf::from("/var/lib/cloud-agent/vms/shop-postgres/firecracker.sock"))
        );
        assert_eq!(api_socket_in(b"/usr/bin/curl\0--api-sock\0/x\0"), None, "not firecracker");
        assert_eq!(api_socket_in(b"/usr/bin/firecracker\0--version\0"), None);
    }
}
