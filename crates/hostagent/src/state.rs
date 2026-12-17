use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use firecracker::{NetSpec, RunningVm, VmSpec};
use network::TapConfig;
use proto::{BuildRequest, BuildResult, CreateVmRequest, VmInfo, WorkloadKind, HOST_GATEWAY_PLACEHOLDER};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{watch, Mutex};

use crate::config::Config;

/// Port of the guest agent (`ca-guest`) inside every VM.
pub const GUEST_AGENT_PORT: u16 = 9000;
/// Lines of build output returned to the control plane.
const BUILD_LOG_LINES: usize = 1000;

pub struct VmEntry {
    pub info: VmInfo,
    pub vm: RunningVm,
}

#[derive(Default)]
pub struct Inner {
    pub vms: HashMap<String, VmEntry>,
    /// Network indexes (1..=254) in use, including VMs that are still booting and builds.
    pub used_indexes: HashSet<u8>,
    /// IDs of VMs that are booting and of builds that are running, so the same ID can't be
    /// used twice at once.
    pub booting: HashSet<String>,
}

/// Result of a running build, shared with every request waiting for it.
pub type BuildWatch = watch::Receiver<Option<Arc<std::result::Result<BuildResult, String>>>>;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub inner: Arc<Mutex<Inner>>,
    /// Builds in progress. A second `POST /builds` with the same id (a control plane that
    /// restarted mid-build) waits for the running one instead of failing.
    pub builds: Arc<Mutex<HashMap<String, BuildWatch>>>,
}

impl AppState {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg: Arc::new(cfg),
            inner: Arc::new(Mutex::new(Inner::default())),
            builds: Arc::default(),
        }
    }

    /// The rootfs a VM or build starts from: a runtime image, or the base rootfs.
    /// Err: a message saying how to install the missing image.
    pub fn image_path(&self, image: Option<&str>) -> std::result::Result<PathBuf, String> {
        let Some(name) = image else {
            return Ok(self.cfg.base_rootfs.clone());
        };
        let valid = !name.is_empty()
            && name.len() <= 32
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !valid {
            return Err(format!("invalid image name {name:?}"));
        }
        let path = self.cfg.images_dir.join(format!("{name}.ext4"));
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "runtime image {name} is not installed on this host ({} is missing); \
                 build it with `sudo images/build-runtime.sh {name}`",
                path.display()
            ))
        }
    }

    pub fn artifact_path(&self, id: &str) -> PathBuf {
        self.cfg.artifacts_dir.join(format!("{id}.ext4"))
    }

    /// Runtime images installed on this host.
    pub fn images(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.cfg.images_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".ext4").map(str::to_owned))
            .collect();
        names.sort();
        names
    }

    /// Takes a free network index for `id`. Err(None): no free slot; Err(Some(_)): id in use.
    pub async fn reserve(&self, id: &str) -> std::result::Result<u8, Option<String>> {
        let mut inner = self.inner.lock().await;
        if inner.vms.contains_key(id) || inner.booting.contains(id) {
            return Err(Some(format!("VM or build {id} already exists")));
        }
        let index = (1..=254u8).find(|i| !inner.used_indexes.contains(i)).ok_or(None)?;
        inner.used_indexes.insert(index);
        inner.booting.insert(id.to_string());
        Ok(index)
    }

    /// Ends a reservation. `entry`: the VM that now holds the index; None frees the index.
    pub async fn release(&self, id: &str, index: u8, entry: Option<VmEntry>) {
        let mut inner = self.inner.lock().await;
        inner.booting.remove(id);
        match entry {
            Some(entry) => {
                inner.vms.insert(id.to_string(), entry);
            }
            None => {
                inner.used_indexes.remove(&index);
            }
        }
    }

    /// Tap device, rootfs (a copy of the image, or the build artifact moved in place), bake, boot.
    /// On error the caller releases the index.
    pub async fn boot(&self, req: &CreateVmRequest, index: u8) -> Result<VmEntry> {
        let cfg = &self.cfg;
        let tap = TapConfig::for_index(index);
        let work_dir = cfg.work_dir.join(&req.id);
        let _ = tokio::fs::remove_dir_all(&work_dir).await;
        tokio::fs::create_dir_all(&work_dir).await?;

        let rootfs = work_dir.join("rootfs.ext4");
        let base = match &req.artifact {
            Some(artifact) => {
                move_file(&self.artifact_path(artifact), &rootfs)
                    .await
                    .with_context(|| format!("using build artifact {artifact}"))?;
                None
            }
            None => Some(self.image_path(req.image.as_deref()).map_err(anyhow::Error::msg)?),
        };

        network::create_tap(&tap).await?;

        let gateway = tap.host_ip.to_string();
        let port = match req.kind {
            WorkloadKind::Web => req.port,
            WorkloadKind::Worker => None,
        };
        let env: BTreeMap<String, String> = req
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.replace(HOST_GATEWAY_PLACEHOLDER, &gateway)))
            .chain(port.map(|p| ("PORT".to_string(), p.to_string())))
            .collect();

        builder::bake(&builder::BakeSpec {
            base_rootfs: base.as_deref(),
            out_rootfs: &rootfs,
            app_dir: if req.artifact.is_some() { None } else { req.app_dir.as_deref().map(Path::new) },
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
            kind: req.kind,
            index,
            tap: tap.tap_name,
            host_ip: gateway,
            guest_ip: tap.guest_ip.to_string(),
            guest_mac: tap.guest_mac,
            port,
            pid: vm.pid(),
            state: "running".into(),
            work_dir: work_dir.to_string_lossy().into_owned(),
        };
        Ok(VmEntry { info, vm })
    }

    /// Runs a build VM to completion. A failing build command is `Ok` with `ok: false`;
    /// `Err` means the build could not be run (image copy, mount, tap, Firecracker).
    pub async fn build(&self, req: &BuildRequest, index: u8) -> Result<BuildResult> {
        let started = Instant::now();
        let base = self.image_path(req.image.as_deref()).map_err(anyhow::Error::msg)?;
        let tap = TapConfig::for_index(index);
        let work_dir = self.cfg.work_dir.join(format!("{}.build", req.id));
        let _ = tokio::fs::remove_dir_all(&work_dir).await;
        tokio::fs::create_dir_all(&work_dir).await?;
        tokio::fs::create_dir_all(&self.cfg.artifacts_dir).await?;
        let partial = self.cfg.artifacts_dir.join(format!("{}.ext4.partial", req.id));
        let _ = tokio::fs::remove_file(&partial).await;

        network::create_tap(&tap).await?;
        let outcome = self.run_build(req, &base, &partial, &tap, &work_dir).await;
        if let Err(e) = network::delete_tap(&tap.tap_name).await {
            tracing::warn!(tap = %tap.tap_name, error = %e, "could not delete build tap");
        }
        let _ = tokio::fs::remove_dir_all(&work_dir).await;

        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                let _ = tokio::fs::remove_file(&partial).await;
                return Err(e);
            }
        };
        if outcome.ok {
            tokio::fs::rename(&partial, self.artifact_path(&req.id)).await?;
        } else {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        let result = BuildResult {
            id: req.id.clone(),
            ok: outcome.ok,
            exit_code: outcome.exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
            log: outcome.log,
            error: outcome.error,
        };
        tracing::info!(id = %req.id, ok = result.ok, exit_code = ?result.exit_code, ms = result.duration_ms, "build finished");
        Ok(result)
    }

    async fn run_build(
        &self,
        req: &BuildRequest,
        base: &Path,
        partial: &Path,
        tap: &TapConfig,
        work_dir: &Path,
    ) -> Result<BuildOutcome> {
        let cfg = &self.cfg;
        builder::prepare_build(&builder::BuildSpec {
            base_rootfs: base,
            out_rootfs: partial,
            app_dir: Path::new(&req.app_dir),
            command: &req.command,
            gateway: tap.host_ip,
            nameserver: &cfg.nameserver,
        })
        .await?;

        let mut vm = firecracker::spawn_and_boot(&VmSpec {
            firecracker_bin: cfg.firecracker_bin.clone(),
            work_dir: work_dir.to_path_buf(),
            kernel: cfg.kernel.clone(),
            rootfs: partial.to_path_buf(),
            boot_args: cfg.boot_args.clone(),
            vcpus: req.vcpus,
            mem_mib: req.mem_mib,
            net: Some(NetSpec {
                tap_name: tap.tap_name.clone(),
                guest_mac: tap.guest_mac.clone(),
            }),
        })
        .await?;
        tracing::info!(id = %req.id, command = %req.command, "build VM started");

        let finished = vm.wait_exit(Duration::from_secs(req.timeout_secs)).await;
        let console = tokio::fs::read_to_string(vm.console_log()).await.unwrap_or_default();
        let _ = vm.shutdown().await; // kills it if it timed out; a no-op otherwise

        let output = builder::finish_build(partial).await?;
        Ok(BuildOutcome::from_output(finished, req.timeout_secs, output, &console))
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

    /// Removes what a crash may have left: half-written artifacts and build work dirs.
    pub async fn clean_leftovers(&self) {
        for (dir, suffix) in [(&self.cfg.artifacts_dir, ".ext4.partial"), (&self.cfg.work_dir, ".build")] {
            let Ok(mut entries) = tokio::fs::read_dir(dir).await else { continue };
            while let Ok(Some(e)) = entries.next_entry().await {
                if e.file_name().to_string_lossy().ends_with(suffix) {
                    let path = e.path();
                    let _ = tokio::fs::remove_file(&path).await;
                    let _ = tokio::fs::remove_dir_all(&path).await;
                    tracing::info!(path = %path.display(), "removed leftover from an interrupted build");
                }
            }
        }
    }
}

struct BuildOutcome {
    ok: bool,
    exit_code: Option<i32>,
    log: Vec<String>,
    error: Option<String>,
}

impl BuildOutcome {
    fn from_output(finished: bool, timeout_secs: u64, output: builder::BuildOutput, console: &str) -> Self {
        let build_log = last_lines(&output.log, BUILD_LOG_LINES);
        let console_tail = || last_lines(console, 60);
        let exit_code = output.exit_code;
        let (ok, error, log) = match (finished, exit_code) {
            (false, _) => {
                let log = if build_log.is_empty() { console_tail() } else { build_log };
                (false, Some(format!("build timed out after {timeout_secs}s")), log)
            }
            (true, Some(0)) => (true, None, build_log),
            (true, Some(code)) => (false, Some(format!("build command exited with code {code}")), build_log),
            (true, None) => (
                false,
                Some("the build VM stopped before the build reported a result; see the console below".into()),
                console_tail(),
            ),
        };
        Self { ok, exit_code, log, error }
    }
}

fn last_lines(text: &str, n: usize) -> Vec<String> {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect()
}

/// `rename`, or copy + delete when the two paths are on different filesystems.
async fn move_file(from: &Path, to: &Path) -> Result<()> {
    if tokio::fs::rename(from, to).await.is_ok() {
        return Ok(());
    }
    if !from.is_file() {
        anyhow::bail!("{} does not exist", from.display());
    }
    let status = tokio::process::Command::new("cp")
        .arg("--sparse=always")
        .arg(from)
        .arg(to)
        .status()
        .await?;
    if !status.success() {
        anyhow::bail!("copying {} to {} failed", from.display(), to.display());
    }
    tokio::fs::remove_file(from).await?;
    Ok(())
}

// ---------------------------------------------------------------- readiness probes

/// What the guest agent reports about the app (None: the guest agent did not answer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestHealth {
    pub app_active: bool,
    pub app_restarts: Option<u32>,
}

/// Does `ip:port` accept a TCP connection from the host?
pub async fn tcp_open(ip: &str, port: u16) -> std::result::Result<(), String> {
    let addr: SocketAddr = format!("{ip}:{port}").parse().map_err(|e| format!("{e}"))?;
    match tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(addr)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("timed out".into()),
    }
}

/// `GET path` on the guest agent; returns the JSON body.
pub async fn guest_get(ip: &str, path: &str) -> Option<serde_json::Value> {
    let addr: SocketAddr = format!("{ip}:{GUEST_AGENT_PORT}").parse().ok()?;
    let fetch = async {
        let mut stream = TcpStream::connect(addr).await.ok()?;
        stream
            .write_all(format!("GET {path} HTTP/1.0\r\nHost: {ip}\r\n\r\n").as_bytes())
            .await
            .ok()?;
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.ok()?;
        parse_http_json(&buf)
    };
    tokio::time::timeout(Duration::from_secs(2), fetch).await.ok().flatten()
}

pub async fn guest_health(ip: &str) -> Option<GuestHealth> {
    let v = guest_get(ip, "/health").await?;
    Some(GuestHealth {
        app_active: v["app_active"].as_bool().unwrap_or(false),
        app_restarts: v["app_restarts"].as_u64().map(|n| n as u32),
    })
}

fn parse_http_json(response: &[u8]) -> Option<serde_json::Value> {
    let text = std::str::from_utf8(response).ok()?;
    let (_, body) = text.split_once("\r\n\r\n")?;
    serde_json::from_str(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_agent_responses_are_parsed() {
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true,\"app_active\":true,\"app_restarts\":3}";
        let v = parse_http_json(resp).unwrap();
        assert_eq!(v["app_active"], true);
        assert_eq!(v["app_restarts"], 3);
        assert!(parse_http_json(b"garbage").is_none());
    }

    fn output(code: Option<i32>, log: &str) -> builder::BuildOutput {
        builder::BuildOutput { exit_code: code, log: log.into() }
    }

    #[test]
    fn build_outcomes() {
        let ok = BuildOutcome::from_output(true, 900, output(Some(0), "+ pip install\nok"), "console");
        assert!(ok.ok && ok.error.is_none());
        assert_eq!(ok.log, vec!["+ pip install", "ok"]);

        let failed = BuildOutcome::from_output(true, 900, output(Some(1), "ERROR: no such package"), "console");
        assert!(!failed.ok);
        assert_eq!(failed.error.as_deref(), Some("build command exited with code 1"));
        assert_eq!(failed.log, vec!["ERROR: no such package"]);

        let timeout = BuildOutcome::from_output(false, 5, output(None, ""), "kernel line\nsystemd line");
        assert_eq!(timeout.error.as_deref(), Some("build timed out after 5s"));
        assert_eq!(timeout.log, vec!["kernel line", "systemd line"], "console when there is no build log");

        let never_ran = BuildOutcome::from_output(true, 900, output(None, ""), "Kernel panic");
        assert!(!never_ran.ok);
        assert!(never_ran.error.unwrap().contains("before the build reported a result"));
        assert_eq!(never_ran.log, vec!["Kernel panic"]);
    }

    #[test]
    fn last_lines_keeps_the_tail() {
        assert_eq!(last_lines("a\nb\nc", 2), vec!["b", "c"]);
        assert_eq!(last_lines("", 2), Vec::<String>::new());
    }
}
