use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use firecracker::{NetSpec, RunningVm, VmSpec};
use network::TapConfig;
use proto::{
    BackupInfo, BuildRequest, BuildResult, CreateVmRequest, RestoreResult, StopAllResult, VmInfo, VolumeInfo, WorkloadKind,
    HOST_GATEWAY_PLACEHOLDER,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{watch, Mutex};

use crate::config::Config;
use crate::backups::Backups;
use crate::specs;
use crate::volumes::{self, Volumes};

/// Port of the guest agent (`ca-guest`) inside every VM.
pub const GUEST_AGENT_PORT: u16 = 9000;
/// Lines of build output returned to the control plane.
const BUILD_LOG_LINES: usize = 1000;

pub struct VmEntry {
    pub info: VmInfo,
    pub vm: RunningVm,
    /// What it was created with (booted again from this if it is durable).
    pub req: CreateVmRequest,
    /// Firewall exceptions this VM opened to other VMs.
    pub links: Vec<ActiveLink>,
    pub started: Instant,
    /// An app VM that ended by itself: when that was noticed.
    pub exited: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveLink {
    pub target: String,
    pub from_tap: String,
    pub to_tap: String,
    pub port: u16,
}

/// A VM that is not running now but will be: a durable VM that exited, or any VM that was not
/// running when the host agent started (after a reboot, or it crashed meanwhile). It keeps its
/// network index and volumes; the supervisor boots it again at `retry_at`.
pub struct DownVm {
    pub info: VmInfo,
    pub req: CreateVmRequest,
    /// Boots in a row that ended (or failed) within [`STABLE_AFTER`]; drives the backoff.
    pub failures: u32,
    pub retry_at: Instant,
    pub last_error: Option<String>,
    /// Since when it is down. An app waits for its databases, but not forever.
    pub since: Instant,
}

impl DownVm {
    fn new(info: VmInfo, req: CreateVmRequest, failures: u32, last_error: Option<String>) -> Self {
        let now = Instant::now();
        let info = VmInfo { state: "restarting".into(), pid: None, ..info };
        Self { info, req, failures, retry_at: now + restart_backoff(failures), last_error, since: now }
    }

    /// An app VM that can't be booted: shown as `exited`, so the control plane marks it lost.
    fn given_up(&self) -> bool {
        !self.req.durable && self.failures >= APP_BOOT_ATTEMPTS
    }
}

/// A VM stopped with `POST /vms/{id}/stop`. It keeps its disk and network index, not its
/// volumes: the next version of the app needs them. If that version fails, this one is started
/// again as it was.
pub struct ParkedVm {
    pub info: VmInfo,
    pub req: CreateVmRequest,
}

/// Owner of a volume that is being copied, restored or resized while no VM uses it.
const VOLUME_OP: &str = "(a backup, restore or resize)";

/// Why an operation on a VM or volume did not happen.
#[derive(Debug)]
pub enum OpError {
    NotFound(String),
    Conflict(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for OpError {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

/// A durable VM that ran this long counts as stable again (its backoff starts over).
const STABLE_AFTER: Duration = Duration::from_secs(60);
const SUPERVISE_EVERY: Duration = Duration::from_secs(2);
/// Failed boots in a row after which an app VM is not tried again (databases always are).
const APP_BOOT_ATTEMPTS: u32 = 5;
/// After a reboot, an app VM waits this long for its databases to answer.
const WAIT_FOR_DATABASES: Duration = Duration::from_secs(90);
/// An app VM that ended by itself is not booted again by a later host agent. Only after this
/// time, because when the machine goes down its VMs may end just before the host agent does.
const FORGET_EXITED_AFTER: Duration = Duration::from_secs(30);
/// How long the host agent waits for work in progress before it ends.
const FINISH_WITHIN: Duration = Duration::from_secs(60);

/// Wait before booting a durable VM again: 0 s, 2 s, 4 s, ... at most 2 min.
pub fn restart_backoff(failures: u32) -> Duration {
    if failures == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs((2u64 << failures.min(10).saturating_sub(1)).min(120))
}

#[derive(Default)]
pub struct Inner {
    pub vms: HashMap<String, VmEntry>,
    /// VMs that are down and will be booted again.
    pub down: HashMap<String, DownVm>,
    /// Network indexes (1..=254) in use, including VMs that are still booting, durable VMs that
    /// are down, and builds.
    pub used_indexes: HashSet<u8>,
    /// IDs of VMs that are booting and of builds that are running, so the same ID can't be
    /// used twice at once.
    pub booting: HashSet<String>,
    /// Volume id -> the VM it is attached to (also while that VM boots or is down).
    pub volumes_in_use: HashMap<String, String>,
    /// Stopped on request; see [`ParkedVm`].
    pub parked: HashMap<String, ParkedVm>,
    /// VMs being stopped, started, or paused for a backup: hands off until that is done.
    pub busy: HashSet<String>,
    /// VMs being removed: shutting down, or their tap, work dir and saved spec are being
    /// deleted. Also in `busy`. Until that is done their id, index and volumes stay taken, so a
    /// new VM with the same id can't get a tap and work dir that are about to be deleted.
    pub removing: HashSet<String>,
}

/// A VM taken off the lists by [`AppState::begin_removal`] that still has to be cleaned up.
struct Removal {
    info: VmInfo,
    /// None: it was not running.
    entry: Option<VmEntry>,
    /// Its own links, and other VMs' links to it.
    links: Vec<ActiveLink>,
}

impl Inner {
    fn exists(&self, id: &str) -> bool {
        self.vms.contains_key(id)
            || self.down.contains_key(id)
            || self.parked.contains_key(id)
            || self.booting.contains(id)
            || self.removing.contains(id)
    }

    fn park(&mut self, e: &VmEntry) {
        let vm = ParkedVm { info: stopped_info(&e.info), req: e.req.clone() };
        self.parked.insert(e.info.id.clone(), vm);
    }

    /// The tap device of a VM that exists (running or down).
    fn tap_of(&self, id: &str) -> Option<String> {
        self.vms
            .get(id)
            .map(|e| e.info.tap.clone())
            .or_else(|| self.down.get(id).map(|d| d.info.tap.clone()))
    }

    /// The links `req` asks for whose target is there.
    fn links_of(&self, req: &CreateVmRequest, from_tap: &str) -> Vec<ActiveLink> {
        let link = |l: &proto::VmLink| {
            let to_tap = self.tap_of(&l.vm)?;
            Some(ActiveLink { target: l.vm.clone(), from_tap: from_tap.to_string(), to_tap, port: l.port })
        };
        req.links.iter().filter_map(link).collect()
    }

    /// Links other VMs asked for to `id` that are not in place (it was removed and is back,
    /// e.g. a database VM created again by the control plane's repair). Added to those VMs;
    /// the caller allows them in the firewall.
    fn adopt_inbound(&mut self, id: &str, to_tap: &str) -> Vec<ActiveLink> {
        let mut added = Vec::new();
        for (other_id, other) in self.vms.iter_mut() {
            if other_id == id {
                continue;
            }
            for want in other.req.links.iter().filter(|l| l.vm == id) {
                let present = other.links.iter().any(|l| l.target == id && l.port == want.port);
                if !present {
                    let link = ActiveLink {
                        target: id.to_string(),
                        from_tap: other.info.tap.clone(),
                        to_tap: to_tap.to_string(),
                        port: want.port,
                    };
                    other.links.push(link.clone());
                    added.push(link);
                }
            }
        }
        added
    }

    /// What must answer before a VM that is down boots: an app's databases. Nothing for a
    /// database, for a database that no longer exists, or after [`WAIT_FOR_DATABASES`].
    fn needed_first(&self, d: &DownVm) -> Vec<Dependency> {
        if d.since.elapsed() >= WAIT_FOR_DATABASES {
            return vec![];
        }
        let state = |l: &proto::VmLink| match self.vms.get(&l.vm) {
            Some(e) => Some(Dependency::Running(e.info.guest_ip.clone(), l.port)),
            None => self.down.contains_key(&l.vm).then_some(Dependency::Down),
        };
        d.req.links.iter().filter_map(state).collect()
    }

    /// Gives back a VM's network index and the volumes it holds.
    fn free(&mut self, id: &str, index: u8) {
        self.used_indexes.remove(&index);
        self.free_volumes(id);
    }

    fn free_volumes(&mut self, id: &str) {
        self.volumes_in_use.retain(|_, owner| owner != id);
    }
}

/// Another VM that an app needs before it boots.
#[derive(Debug, PartialEq, Eq)]
enum Dependency {
    /// Its address and port; it may still be starting.
    Running(String, u16),
    Down,
}

/// What [`AppState::take_over_saved`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Still running: taken over without a break.
    pub running: usize,
    /// Not running: being booted again.
    pub down: usize,
}

/// Why a VM could not be reserved.
#[derive(Debug, PartialEq, Eq)]
pub enum ReserveError {
    Exists(String),
    NoCapacity,
    VolumeBusy(String),
}

/// Result of a running build, shared with every request waiting for it.
/// Filled when the build has ended.
pub type BuildWatch = watch::Receiver<Option<Arc<std::result::Result<BuildResult, String>>>>;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub inner: Arc<Mutex<Inner>>,
    /// Builds in progress. A second `POST /builds` with the same id (a control plane that
    /// restarted mid-build) waits for the running one instead of failing.
    pub builds: Arc<Mutex<HashMap<String, BuildWatch>>>,
    pub volumes: Volumes,
    pub backups: Backups,
    /// Counts the calls of [`AppState::stop_all`]; a build that sees it change ends.
    stop_builds: Arc<watch::Sender<u64>>,
}

impl AppState {
    pub fn new(cfg: Config) -> Self {
        let volumes = Volumes::new(cfg.volumes_dir.clone());
        let backups = Backups::new(cfg.backups_dir.clone());
        Self {
            cfg: Arc::new(cfg),
            inner: Arc::new(Mutex::new(Inner::default())),
            builds: Arc::default(),
            volumes,
            backups,
            stop_builds: Arc::new(watch::Sender::new(0)),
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

    /// Takes a network index for `id` (`preferred` if it is free) and its volumes.
    pub async fn reserve(&self, id: &str, preferred: Option<u8>, volumes: &[String]) -> std::result::Result<u8, ReserveError> {
        let mut inner = self.inner.lock().await;
        if inner.exists(id) {
            return Err(ReserveError::Exists(format!("VM or build {id} already exists")));
        }
        if let Some((v, owner)) = volumes.iter().find_map(|v| inner.volumes_in_use.get(v).map(|o| (v, o))) {
            return Err(ReserveError::VolumeBusy(format!("volume {v} is attached to VM {owner}")));
        }
        let index = preferred
            .filter(|i| (1..=254).contains(i) && !inner.used_indexes.contains(i))
            .or_else(|| (1..=254u8).find(|i| !inner.used_indexes.contains(i)))
            .ok_or(ReserveError::NoCapacity)?;
        inner.used_indexes.insert(index);
        inner.booting.insert(id.to_string());
        for v in volumes {
            inner.volumes_in_use.insert(v.clone(), id.to_string());
        }
        Ok(index)
    }

    /// Ends a reservation. `entry`: the VM that now holds the index; None frees the index and
    /// the volumes.
    pub async fn release(&self, id: &str, index: u8, entry: Option<VmEntry>) {
        let mut inner = self.inner.lock().await;
        inner.booting.remove(id);
        match entry {
            Some(entry) => {
                let inbound = inner.adopt_inbound(id, &entry.info.tap);
                inner.vms.insert(id.to_string(), entry);
                drop(inner);
                allow(&inbound).await;
            }
            None => inner.free(id, index),
        }
    }

    /// Tap device, links, rootfs (a copy of the image, or the build artifact moved in place),
    /// bake, boot. On error the caller releases the index; links made here are revoked.
    pub async fn boot(&self, req: &CreateVmRequest, index: u8) -> Result<VmEntry> {
        self.boot_disk(req, index, Disk::Fresh).await
    }

    async fn boot_disk(&self, req: &CreateVmRequest, index: u8, disk: Disk) -> Result<VmEntry> {
        let tap = TapConfig::for_index(index);

        let mut drives = Vec::new();
        let mut uuids = Vec::new();
        for m in &req.volumes {
            let vol = self
                .volumes
                .get(&m.volume)
                .await?
                .with_context(|| format!("volume {} does not exist (create it with POST /volumes)", m.volume))?;
            drives.push(PathBuf::from(&vol.path));
            uuids.push(vol.uuid);
        }
        let mounts: Vec<builder::Mount> = req
            .volumes
            .iter()
            .zip(&uuids)
            .map(|(m, uuid)| builder::Mount { uuid, path: &m.mount })
            .collect();

        let links = {
            let inner = self.inner.lock().await;
            let gone = req.links.iter().find(|l| inner.tap_of(&l.vm).is_none());
            match gone {
                // A new app needs all its databases. One that ran before may have lost one since.
                Some(l) if disk == Disk::Fresh => {
                    anyhow::bail!("link target VM {} does not exist on this host", l.vm)
                }
                Some(l) => tracing::warn!(id = %req.id, target = %l.vm, "its database VM is gone; booting without that link"),
                None => {}
            }
            inner.links_of(req, &tap.tap_name)
        };
        if disk == Disk::Keep {
            // It may have been cut off in the middle of a write.
            volumes::check_fs(&self.cfg.work_dir.join(&req.id).join("rootfs.ext4")).await?;
        }
        for l in &links {
            network::allow_link(&l.from_tap, &l.to_tap, l.port).await?;
        }
        match self.boot_vm(req, index, disk, &tap, drives, &mounts).await {
            Ok((info, vm)) => Ok(VmEntry { info, vm, req: req.clone(), links, started: Instant::now(), exited: None }),
            Err(e) => {
                revoke(&links).await;
                Err(e)
            }
        }
    }

    async fn boot_vm(
        &self,
        req: &CreateVmRequest,
        index: u8,
        disk: Disk,
        tap: &TapConfig,
        drives: Vec<PathBuf>,
        mounts: &[builder::Mount<'_>],
    ) -> Result<(VmInfo, RunningVm)> {
        let cfg = &self.cfg;
        let work_dir = cfg.work_dir.join(&req.id);
        let rootfs = work_dir.join("rootfs.ext4");
        if disk == Disk::Fresh {
            let _ = tokio::fs::remove_dir_all(&work_dir).await;
            tokio::fs::create_dir_all(&work_dir).await?;
        } else if !rootfs.is_file() {
            anyhow::bail!("the disk of VM {} is gone", req.id);
        }

        let base = match &req.artifact {
            _ if disk == Disk::Keep => None,
            Some(artifact) => {
                move_file(&self.artifact_path(artifact), &rootfs)
                    .await
                    .with_context(|| format!("using build artifact {artifact}"))?;
                None
            }
            None => Some(self.image_path(req.image.as_deref()).map_err(anyhow::Error::msg)?),
        };

        network::create_tap(tap).await?;

        let gateway = tap.host_ip.to_string();
        let port = match req.kind {
            WorkloadKind::Web | WorkloadKind::Service => req.port,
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
            app_dir: if req.artifact.is_some() || disk == Disk::Keep { None } else { req.app_dir.as_deref().map(Path::new) },
            start_command: req.start_command.as_deref(),
            env: &env,
            gateway: tap.host_ip,
            nameserver: &cfg.nameserver,
            guest_agent_bin: cfg.guest_agent_bin.as_deref(),
            mounts,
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
            drives,
        })
        .await?;

        let info = VmInfo {
            id: req.id.clone(),
            kind: req.kind,
            index,
            tap: tap.tap_name.clone(),
            host_ip: gateway,
            guest_ip: tap.guest_ip.to_string(),
            guest_mac: tap.guest_mac.clone(),
            port,
            pid: vm.pid(),
            state: "running".into(),
            work_dir: work_dir.to_string_lossy().into_owned(),
            durable: req.durable,
            volumes: req.volumes.iter().map(|m| m.volume.clone()).collect(),
            restarts: 0,
        };
        Ok((info, vm))
    }

    /// Removes a VM (running or down): its links (also other VMs' links to it), the VM (a
    /// durable one gets [`Config::stop_grace`] to shut down), its tap, work dir and saved spec.
    /// Its volumes are kept. Only then can its id, index and volumes be used again.
    /// Err(true): no such VM; Err(false): it is booting right now.
    pub async fn remove_vm(&self, id: &str) -> std::result::Result<(), bool> {
        let removal = self.begin_removal(id).await?;
        // In its own task: if the caller disconnects, the clean-up still finishes.
        let st = self.clone();
        if let Err(e) = tokio::spawn(async move { st.finish_removal(removal).await }).await {
            tracing::error!(id, error = %e, "removing the VM failed");
        }
        Ok(())
    }

    /// Takes the VM off the lists and marks it as being removed.
    async fn begin_removal(&self, id: &str) -> std::result::Result<Removal, bool> {
        let mut inner = self.lock_idle(id).await;
        if inner.booting.contains(id) {
            return Err(false);
        }
        let (info, entry) = if let Some(e) = inner.vms.remove(id) {
            (e.info.clone(), Some(e))
        } else if let Some(d) = inner.down.remove(id) {
            (d.info, None)
        } else if let Some(p) = inner.parked.remove(id) {
            (p.info, None)
        } else {
            return Err(true);
        };
        inner.busy.insert(id.to_string());
        inner.removing.insert(id.to_string());
        // Other VMs' links to this one go too: its index (and tap) may be reused.
        let mut links = Vec::new();
        for other in inner.vms.values_mut() {
            other.links.retain(|l| {
                let to_it = l.target == id;
                if to_it {
                    links.push(l.clone());
                }
                !to_it
            });
        }
        if let Some(e) = &entry {
            links.extend(e.links.iter().cloned());
        }
        Ok(Removal { info, entry, links })
    }

    /// Stops the VM, deletes what it had, and last takes the mark away.
    async fn finish_removal(&self, Removal { info, entry, links }: Removal) {
        let id = info.id.as_str();
        // First: if the host agent dies half-way, the next one stops this VM instead of
        // taking it over.
        specs::remove(&self.cfg.specs_dir, id).await;
        revoke(&links).await;
        if let Some(e) = entry {
            if info.durable || !info.volumes.is_empty() {
                let _ = e.vm.stop(self.cfg.stop_grace).await;
            } else {
                let _ = e.vm.shutdown().await;
            }
        }
        if let Err(e) = network::delete_tap(&info.tap).await {
            tracing::debug!(tap = %info.tap, error = %e, "tap already gone");
        }
        let _ = tokio::fs::remove_dir_all(&info.work_dir).await;
        let mut inner = self.inner.lock().await;
        inner.removing.remove(id);
        inner.busy.remove(id);
        inner.free(id, info.index);
        tracing::info!(id, "VM removed");
    }

    /// The state, once no operation is running on VM `id` (a backup pauses it for a moment, a
    /// restore stops it).
    async fn lock_idle(&self, id: &str) -> tokio::sync::MutexGuard<'_, Inner> {
        loop {
            let inner = self.inner.lock().await;
            if !inner.busy.contains(id) {
                return inner;
            }
            drop(inner);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Stops an app VM cleanly and gives its volumes back, but keeps its disk and IP, so
    /// [`Self::start_vm`] can bring it back as it was. Stopping a stopped VM is fine.
    pub async fn stop_vm(&self, id: &str) -> std::result::Result<VmInfo, OpError> {
        let entry = {
            let mut inner = self.lock_idle(id).await;
            if let Some(p) = inner.parked.get(id) {
                return Ok(p.info.clone());
            }
            if inner.booting.contains(id) {
                return Err(OpError::Conflict(format!("VM {id} is booting")));
            }
            let durable = inner.vms.get(id).map(|e| e.req.durable).or(inner.down.get(id).map(|d| d.req.durable));
            if durable == Some(true) {
                return Err(OpError::Conflict(format!("VM {id} is durable (kept running); delete it instead")));
            }
            if let Some(d) = inner.down.remove(id) {
                // Not running yet after a reboot: then it just stays off.
                let vm = ParkedVm { info: stopped_info(&d.info), req: d.req };
                let saved = (vm.info.clone(), vm.req.clone());
                inner.parked.insert(id.to_string(), vm);
                inner.free_volumes(id);
                self.save(&saved.0, &saved.1).await;
                return Ok(saved.0);
            }
            let e = inner.vms.remove(id).ok_or_else(|| OpError::NotFound(format!("VM {id} not found")))?;
            inner.park(&e);
            inner.busy.insert(id.to_string());
            e
        };
        revoke(&entry.links).await;
        let info = stopped_info(&entry.info);
        let _ = entry.vm.stop(self.cfg.stop_grace).await;
        self.save(&info, &entry.req).await;
        let mut inner = self.inner.lock().await;
        inner.busy.remove(id);
        inner.free_volumes(id);
        tracing::info!(id, "VM stopped; its disk is kept");
        Ok(info)
    }

    /// Boots a VM stopped by [`Self::stop_vm`] again: same disk, same IP, same volumes.
    pub async fn start_vm(&self, id: &str) -> std::result::Result<VmInfo, OpError> {
        let (req, index) = {
            let mut inner = self.lock_idle(id).await;
            if let Some(e) = inner.vms.get(id) {
                return Ok(e.info.clone());
            }
            let p = inner.parked.get(id).ok_or_else(|| OpError::NotFound(format!("no stopped VM {id}")))?;
            let (req, index) = (p.req.clone(), p.info.index);
            for m in &req.volumes {
                if let Some(owner) = inner.volumes_in_use.get(&m.volume).filter(|o| *o != id) {
                    return Err(OpError::Conflict(format!("volume {} is attached to VM {owner}", m.volume)));
                }
            }
            for m in &req.volumes {
                inner.volumes_in_use.insert(m.volume.clone(), id.to_string());
            }
            inner.busy.insert(id.to_string());
            (req, index)
        };
        let mut result = self.boot_disk(&req, index, Disk::Keep).await;
        if let Ok(entry) = &mut result {
            self.save_running(entry).await;
        }
        let mut inner = self.inner.lock().await;
        inner.busy.remove(id);
        match result {
            Ok(entry) => {
                let info = entry.info.clone();
                inner.parked.remove(id);
                let inbound = inner.adopt_inbound(id, &info.tap);
                inner.vms.insert(id.to_string(), entry);
                drop(inner);
                allow(&inbound).await;
                tracing::info!(id, ip = %info.guest_ip, "stopped VM started again");
                Ok(info)
            }
            Err(e) => {
                inner.free_volumes(id);
                Err(OpError::Failed(e.context(format!("starting VM {id} again"))))
            }
        }
    }

    /// Copies a volume. A VM that uses it is paused just for the copy.
    pub async fn backup(&self, volume: &str, reason: &str) -> std::result::Result<BackupInfo, OpError> {
        let Some(vol) = self.volumes.get(volume).await? else {
            return Err(OpError::NotFound(format!("volume {volume} not found")));
        };
        let backup_id = new_backup_id(volume);
        let (owner, ip) = {
            let mut inner = self.claim_volume(volume).await?;
            let owner = inner.volumes_in_use.get(volume).cloned().filter(|o| o != VOLUME_OP);
            let running = owner.as_ref().and_then(|o| inner.vms.get_mut(o));
            let ip = match running {
                // Paused by hand: copied as it is, and left paused.
                Some(e) => (e.info.state != "paused" && !e.vm.has_exited()).then(|| e.info.guest_ip.clone()),
                None => None,
            };
            (owner, ip)
        };

        let copied = match (&owner, ip) {
            (Some(owner), Some(ip)) => {
                // Databases sync what they commit themselves; this is for ordinary files.
                guest_sync(&ip).await;
                self.copy_paused(owner, &backup_id, &vol).await
            }
            _ => self.backups.copy(&backup_id, &vol).await.map(|()| 0),
        };
        {
            let mut inner = self.inner.lock().await;
            match &owner {
                Some(o) => {
                    inner.busy.remove(o);
                }
                None => {
                    inner.volumes_in_use.remove(volume);
                }
            }
        }
        Ok(self.backups.finish(&backup_id, &vol, reason, copied?).await?)
    }

    /// Returns how long the VM was paused, in ms.
    async fn copy_paused(&self, owner: &str, backup_id: &str, vol: &VolumeInfo) -> Result<u64> {
        let started = Instant::now();
        {
            let inner = self.inner.lock().await;
            let e = inner.vms.get(owner).with_context(|| format!("VM {owner} stopped"))?;
            e.vm.pause().await.with_context(|| format!("pausing VM {owner}"))?;
        }
        let copied = self.backups.copy(backup_id, vol).await;
        let mut inner = self.inner.lock().await;
        if let Some(e) = inner.vms.get_mut(owner) {
            if let Err(err) = e.vm.resume().await {
                // Never leave it frozen: a durable VM is booted again by the supervisor.
                tracing::error!(vm = owner, error = %format!("{err:#}"), "could not resume the VM after a backup; killing it");
                e.vm.kill();
            }
        }
        copied.map(|()| started.elapsed().as_millis() as u64)
    }

    /// Replaces a volume's data with a backup's. The VM that uses it is stopped for it and
    /// booted again. The data it replaces is backed up first (`pre-restore`).
    pub async fn restore(&self, backup_id: &str) -> std::result::Result<RestoreResult, OpError> {
        let Some(backup) = self.backups.get(backup_id).await? else {
            return Err(OpError::NotFound(format!("backup {backup_id} not found")));
        };
        let volume = backup.volume.clone();
        let op = async {
            let previous = match self.volumes.get(&volume).await {
                Ok(Some(vol)) => {
                    let id = new_backup_id(&volume);
                    self.backups.copy(&id, &vol).await?;
                    Some(self.backups.finish(&id, &vol, "pre-restore", 0).await?)
                }
                Ok(None) => None,
                Err(e) => {
                    tracing::warn!(volume, error = %format!("{e:#}"), "the current data cannot be read; restoring over it");
                    None
                }
            };
            self.volumes.replace(&volume, &self.backups.path(backup_id), backup.size_mib, &backup.uuid).await?;
            Ok(previous)
        };
        let (previous, restarted_vm) = self.volume_offline(&volume, op).await?;
        tracing::info!(volume, backup = backup_id, "volume restored");
        Ok(RestoreResult { restored: backup, previous, restarted_vm })
    }

    /// Grows a volume. The VM that uses it is stopped for it and booted again.
    pub async fn resize_volume(&self, volume: &str, size_mib: u32) -> std::result::Result<VolumeInfo, OpError> {
        match self.volumes.get(volume).await? {
            None => return Err(OpError::NotFound(format!("volume {volume} not found"))),
            Some(v) if size_mib < v.size_mib => {
                return Err(OpError::Conflict(format!("volume {volume} is {} MiB; volumes can only grow", v.size_mib)));
            }
            Some(v) if size_mib == v.size_mib => return Ok(v),
            Some(_) => {}
        }
        Ok(self.volume_offline(volume, self.volumes.resize(volume, size_mib)).await?.0)
    }

    /// Before creating VM `id`: waits until an old VM with that id is completely removed, and
    /// no removal, backup, restore or resize holds these volumes.
    pub async fn wait_until_free(&self, id: &str, volumes: &[String]) {
        loop {
            let held = {
                let inner = self.inner.lock().await;
                let soon_free = |o: &String| o == VOLUME_OP || inner.removing.contains(o);
                inner.removing.contains(id) || volumes.iter().any(|v| inner.volumes_in_use.get(v).is_some_and(soon_free))
            };
            if !held {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Waits for other operations on this volume, then marks the VM that uses it busy; if none
    /// does, marks the volume itself as in use.
    async fn claim_volume(&self, volume: &str) -> std::result::Result<tokio::sync::MutexGuard<'_, Inner>, OpError> {
        loop {
            let mut inner = self.inner.lock().await;
            match inner.volumes_in_use.get(volume).cloned() {
                None => {
                    inner.volumes_in_use.insert(volume.to_string(), VOLUME_OP.into());
                    return Ok(inner);
                }
                Some(o) if o != VOLUME_OP && !inner.busy.contains(&o) => {
                    if inner.booting.contains(&o) {
                        return Err(OpError::Conflict(format!("VM {o} is booting; try again when it is up")));
                    }
                    inner.busy.insert(o);
                    return Ok(inner);
                }
                Some(_) => {}
            }
            drop(inner);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Runs `op` while no VM uses `volume`, then boots the VM again that did (also when `op`
    /// failed). Returns that VM's id.
    async fn volume_offline<T>(
        &self,
        volume: &str,
        op: impl std::future::Future<Output = Result<T>>,
    ) -> std::result::Result<(T, Option<String>), OpError> {
        let (owner, entry) = {
            let mut inner = self.claim_volume(volume).await?;
            let owner = inner.volumes_in_use.get(volume).cloned().filter(|o| o != VOLUME_OP);
            let entry = owner.as_ref().and_then(|o| inner.vms.remove(o));
            if let Some(e) = &entry {
                if e.req.durable {
                    // The supervisor leaves busy VMs alone, so it does not boot it yet.
                    inner.down.insert(e.info.id.clone(), DownVm::new(e.info.clone(), e.req.clone(), 0, None));
                } else {
                    inner.park(e);
                }
            }
            (owner, entry)
        };
        if let Some(e) = entry {
            if !e.req.durable {
                revoke(&e.links).await;
            }
            let _ = e.vm.stop(self.cfg.stop_grace).await;
        }
        let result = op.await;

        let mut inner = self.inner.lock().await;
        let Some(owner) = owner else {
            inner.volumes_in_use.remove(volume);
            return Ok((result?, None));
        };
        inner.busy.remove(&owner);
        if let Some(d) = inner.down.get_mut(&owner) {
            d.retry_at = Instant::now();
            d.failures = 0;
            return Ok((result?, Some(owner)));
        }
        drop(inner);
        let started = self.start_vm(&owner).await;
        let value = result?;
        started?;
        Ok((value, Some(owner)))
    }

    /// On start: takes over the saved VMs that are still running. The others are put back down,
    /// with their index and volumes, and the supervisor boots them. VMs of ours that are not
    /// saved (a build, or one that was being removed) are stopped.
    pub async fn take_over_saved(&self) -> Result<Restored> {
        let saved = specs::load_all(&self.cfg.specs_dir).await?;
        let mut orphans = firecracker::find_orphans(&self.cfg.work_dir);
        let mut restored = Restored::default();
        let mut inner = self.inner.lock().await;
        for spec in saved {
            let id = spec.req.id.clone();
            let info = self.saved_info(&spec);
            if inner.used_indexes.contains(&spec.index) || info.volumes.iter().any(|v| inner.volumes_in_use.contains_key(v)) {
                tracing::error!(id, index = spec.index, "its network index or volume belongs to another saved VM; skipping it");
                continue;
            }
            if spec.state == "stopped" {
                inner.used_indexes.insert(spec.index);
                inner.parked.insert(id, ParkedVm { info: stopped_info(&info), req: spec.req });
                continue;
            }
            match self.take_over(&spec, &info).await {
                Ok(vm) => {
                    orphans.retain(|(pid, _)| Some(*pid) != spec.pid);
                    tracing::info!(id, pid = ?spec.pid, ip = %info.guest_ip, "took over a running VM");
                    let entry = VmEntry { info, vm, req: spec.req, links: vec![], started: Instant::now(), exited: None };
                    inner.vms.insert(id.clone(), entry);
                    restored.running += 1;
                }
                // An app's disk is in its work dir; a durable VM gets a new one from its image.
                Err(e) if !spec.req.durable && !Path::new(&info.work_dir).join("rootfs.ext4").is_file() => {
                    tracing::warn!(id, why = %format!("{e:#}"), "its disk is gone too; forgetting this VM");
                    specs::remove(&self.cfg.specs_dir, &id).await;
                    continue;
                }
                Err(e) => {
                    tracing::info!(id, why = %format!("{e:#}"), "not running; booting it again");
                    inner.down.insert(id.clone(), DownVm::new(info, spec.req.clone(), 0, None));
                    restored.down += 1;
                }
            }
            inner.used_indexes.insert(spec.index);
            let held = inner.vms.get(&id).map(|e| &e.info).or(inner.down.get(&id).map(|d| &d.info));
            for v in held.map(|i| i.volumes.clone()).unwrap_or_default() {
                inner.volumes_in_use.insert(v, id.clone());
            }
        }
        let links: Vec<(String, Vec<ActiveLink>)> =
            inner.vms.iter().map(|(id, e)| (id.clone(), inner.links_of(&e.req, &e.info.tap))).collect();
        for (id, links) in links {
            inner.vms.get_mut(&id).expect("listed above").links = links;
        }
        drop(inner);

        // Before anything boots: they hold taps, IPs and volumes.
        let mut stops = tokio::task::JoinSet::new();
        for (pid, socket) in orphans {
            let grace = self.cfg.stop_grace;
            stops.spawn(async move {
                let clean = firecracker::stop_orphan(pid, &socket, grace).await;
                tracing::warn!(pid, socket = %socket.display(), clean, "stopped a leftover VM that is not saved");
            });
        }
        while stops.join_next().await.is_some() {}
        Ok(restored)
    }

    async fn take_over(&self, spec: &specs::SavedSpec, info: &VmInfo) -> Result<RunningVm> {
        let (Some(pid), Some(started)) = (spec.pid, spec.started) else { anyhow::bail!("no process was saved") };
        let vm = firecracker::adopt(Path::new(&info.work_dir), pid, started)?;
        match vm.is_paused().await {
            Ok(true) if spec.state != "paused" => {
                tracing::warn!(id = %info.id, "it was paused for a backup that was cut off; resuming it");
                vm.resume().await?;
            }
            Ok(_) => {}
            Err(e) => {
                // Not under our control any more; it is booted again.
                let _ = vm.shutdown().await;
                return Err(e);
            }
        }
        Ok(vm)
    }

    fn saved_info(&self, spec: &specs::SavedSpec) -> VmInfo {
        let tap = TapConfig::for_index(spec.index);
        VmInfo {
            id: spec.req.id.clone(),
            kind: spec.req.kind,
            index: spec.index,
            tap: tap.tap_name,
            host_ip: tap.host_ip.to_string(),
            guest_ip: tap.guest_ip.to_string(),
            guest_mac: tap.guest_mac,
            port: spec.req.port.filter(|_| spec.req.kind != WorkloadKind::Worker),
            pid: spec.pid,
            state: spec.state.clone(),
            work_dir: self.cfg.work_dir.join(&spec.req.id).to_string_lossy().into_owned(),
            durable: spec.req.durable,
            volumes: spec.req.volumes.iter().map(|m| m.volume.clone()).collect(),
            restarts: spec.restarts,
        }
    }

    /// The links of all running VMs, for [`network::sync_links`].
    pub async fn active_links(&self) -> Vec<network::Link> {
        let inner = self.inner.lock().await;
        inner.vms.values().flat_map(|e| &e.links).map(|l| (l.from_tap.clone(), l.to_tap.clone(), l.port)).collect()
    }

    /// Saves a VM that has just booted. From then on it survives the host agent.
    pub async fn save_running(&self, entry: &mut VmEntry) {
        if self.save(&entry.info, &entry.req).await {
            entry.vm.keep();
        }
    }

    /// Saves a VM as it is now. If that fails, a running VM stops with the host agent.
    pub async fn save(&self, info: &VmInfo, req: &CreateVmRequest) -> bool {
        let spec = specs::SavedSpec {
            req: req.clone(),
            index: info.index,
            restarts: info.restarts,
            state: info.state.clone(),
            pid: info.pid,
            started: info.pid.and_then(firecracker::start_time),
        };
        let saved = specs::save(&self.cfg.specs_dir, &spec).await;
        if let Err(e) = &saved {
            tracing::error!(id = %info.id, error = %format!("{e:#}"), "could not save the VM; it will not survive a host agent restart");
        }
        saved.is_ok()
    }

    /// Every [`SUPERVISE_EVERY`]: durable VMs that exited are marked down, and down VMs whose
    /// time has come are booted again (on the same index, with the same volumes). App VMs that
    /// exit while the host agent runs stay `exited`; the control plane marks them lost.
    pub fn spawn_supervisor(&self) -> tokio::task::JoinHandle<()> {
        let st = self.clone();
        tokio::spawn(async move {
            loop {
                st.supervise_once().await;
                tokio::time::sleep(SUPERVISE_EVERY).await;
            }
        })
    }

    async fn supervise_once(&self) {
        let (stopped, forget, waiting) = {
            let mut guard = self.inner.lock().await;
            let inner = &mut *guard;
            let mut exited = Vec::new();
            let mut forget = Vec::new();
            for (id, e) in inner.vms.iter_mut() {
                if inner.busy.contains(id) || !e.vm.has_exited() {
                    continue;
                }
                if e.req.durable {
                    exited.push(id.clone());
                } else if e.exited.get_or_insert_with(Instant::now).elapsed() >= FORGET_EXITED_AFTER {
                    e.info.state = "exited".into();
                    forget.push(id.clone());
                }
            }
            let mut stopped = Vec::new();
            for id in exited {
                let e = inner.vms.remove(&id).expect("listed above");
                let failures = if e.started.elapsed() < STABLE_AFTER { 1 } else { 0 };
                tracing::warn!(id, ran_secs = e.started.elapsed().as_secs(), "durable VM exited; booting it again");
                inner.down.insert(id, DownVm::new(e.info.clone(), e.req.clone(), failures, Some("the VM exited".into())));
                stopped.push(e);
            }
            let now = Instant::now();
            let waiting: Vec<(String, Vec<Dependency>)> = inner
                .down
                .iter()
                .filter(|(id, d)| d.retry_at <= now && !d.given_up() && !inner.booting.contains(*id) && !inner.busy.contains(*id))
                .map(|(id, d)| (id.clone(), inner.needed_first(d)))
                .collect();
            (stopped, forget, waiting)
        };
        for e in stopped {
            // Links to it stay valid (same tap after the reboot); only the process goes.
            let _ = e.vm.shutdown().await;
        }
        for id in forget {
            specs::remove(&self.cfg.specs_dir, &id).await;
        }
        let mut checks = tokio::task::JoinSet::new();
        for (id, needed) in waiting {
            checks.spawn(async move {
                for d in &needed {
                    let Dependency::Running(ip, port) = d else { return None };
                    tcp_open(ip, *port).await.ok()?;
                }
                Some(id)
            });
        }
        while let Some(checked) = checks.join_next().await {
            let Ok(Some(id)) = checked else { continue };
            // Looked at again under the lock: it may have been deleted meanwhile.
            let mut inner = self.inner.lock().await;
            if inner.down.contains_key(&id) && !inner.busy.contains(&id) && inner.booting.insert(id.clone()) {
                let st = self.clone();
                tokio::spawn(async move { st.boot_again(&id).await });
            }
        }
    }

    /// Boots a VM that is down: a durable one on a new root disk, an app on the disk it had.
    async fn boot_again(&self, id: &str) {
        let Some((req, info)) = ({
            let inner = self.inner.lock().await;
            inner.down.get(id).map(|d| (d.req.clone(), d.info.clone()))
        }) else {
            self.inner.lock().await.booting.remove(id);
            return;
        };
        let disk = if req.durable { Disk::Fresh } else { Disk::Keep };
        let mut result = self.boot_disk(&req, info.index, disk).await;
        if let Ok(entry) = &mut result {
            entry.info.restarts = info.restarts + 1;
            self.save_running(entry).await;
        }
        let mut inner = self.inner.lock().await;
        inner.booting.remove(id);
        match result {
            Ok(entry) => {
                inner.down.remove(id);
                tracing::info!(id, ip = %entry.info.guest_ip, restarts = entry.info.restarts, "VM booted again");
                let inbound = inner.adopt_inbound(id, &entry.info.tap);
                inner.vms.insert(id.to_string(), entry);
                drop(inner);
                allow(&inbound).await;
            }
            Err(e) => {
                let msg = format!("{e:#}");
                let Some(d) = inner.down.get_mut(id) else { return };
                d.failures += 1;
                d.retry_at = Instant::now() + restart_backoff(d.failures);
                tracing::error!(id, failures = d.failures, retry_in_secs = restart_backoff(d.failures).as_secs(), error = %msg, "could not boot the VM again");
                d.last_error = Some(msg);
                if d.given_up() {
                    tracing::error!(id, "giving up; deploy the app again");
                    d.info.state = "exited".into();
                }
            }
        }
    }

    /// Runs a build VM to completion. A failing build command is `Ok` with `ok: false`;
    /// `Err` means the build could not be run (image copy, mount, tap, Firecracker).
    pub async fn build(&self, req: &BuildRequest, index: u8) -> Result<BuildResult> {
        let started = Instant::now();
        let mut stop = self.stop_builds.subscribe();
        let base = self.image_path(req.image.as_deref()).map_err(anyhow::Error::msg)?;
        let tap = TapConfig::for_index(index);
        let work_dir = self.cfg.work_dir.join(format!("{}.build", req.id));
        let _ = tokio::fs::remove_dir_all(&work_dir).await;
        tokio::fs::create_dir_all(&work_dir).await?;
        tokio::fs::create_dir_all(&self.cfg.artifacts_dir).await?;
        let partial = self.cfg.artifacts_dir.join(format!("{}.ext4.partial", req.id));
        let _ = tokio::fs::remove_file(&partial).await;

        network::create_tap(&tap).await?;
        // Dropping an unfinished build kills its VM.
        let outcome = tokio::select! {
            outcome = self.run_build(req, &base, &partial, &tap, &work_dir) => outcome,
            _ = stop.changed() => Err(anyhow::anyhow!("the build was stopped with all other VMs")),
        };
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
            drives: vec![],
        })
        .await?;
        tracing::info!(id = %req.id, command = %req.command, "build VM started");

        let finished = vm.wait_exit(Duration::from_secs(req.timeout_secs)).await;
        let console = tokio::fs::read_to_string(vm.console_log()).await.unwrap_or_default();
        let _ = vm.shutdown().await; // kills it if it timed out; a no-op otherwise

        let output = builder::finish_build(partial).await?;
        Ok(BuildOutcome::from_output(finished, req.timeout_secs, output, &console))
    }

    /// Before the host agent ends: lets a boot, backup, restore or resize finish, so that no VM
    /// stays paused and none is lost before it is saved. Builds are not waited for; they end
    /// with the host agent.
    pub async fn finish_work(&self) {
        let deadline = Instant::now() + FINISH_WITHIN;
        while Instant::now() < deadline {
            let builds: HashSet<String> = self.builds.lock().await.keys().cloned().collect();
            let inner = self.inner.lock().await;
            let held = inner.volumes_in_use.values().any(|o| o == VOLUME_OP);
            if inner.busy.is_empty() && !held && inner.booting.is_subset(&builds) {
                return;
            }
            drop(inner);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tracing::warn!("some work did not finish in time");
    }

    /// The machine is going down: shuts every VM down, those with data cleanly. They stay
    /// saved, so they all start again with the machine.
    pub async fn power_off(&self) {
        let entries: Vec<VmEntry> = self.inner.lock().await.vms.drain().map(|(_, e)| e).collect();
        let mut tasks = tokio::task::JoinSet::new();
        for e in entries {
            let grace = self.cfg.stop_grace;
            tasks.spawn(async move {
                if e.req.durable || !e.req.volumes.is_empty() {
                    let _ = e.vm.stop(grace).await;
                } else {
                    let _ = e.vm.shutdown().await;
                }
            });
        }
        while tasks.join_next().await.is_some() {}
    }

    /// The kill switch: removes every VM there is now, and ends running builds. Apps and workers
    /// are killed at once; databases and apps with a volume shut down cleanly. Nothing is saved,
    /// so nothing comes back. Volumes are kept. VMs created after the call are left alone.
    pub async fn stop_all(&self) -> StopAllResult {
        self.stop_builds.send_modify(|n| *n += 1);
        let builds: HashSet<String> = self.builds.lock().await.keys().cloned().collect();
        let ids: BTreeSet<String> = {
            let inner = self.inner.lock().await;
            let listed = inner.vms.keys().chain(inner.down.keys()).chain(inner.parked.keys()).chain(&inner.booting);
            listed.filter(|id| !builds.contains(*id)).cloned().collect()
        };
        tracing::warn!(vms = ids.len(), builds = builds.len(), "stopping all VMs");
        let mut tasks = tokio::task::JoinSet::new();
        for id in ids {
            let st = self.clone();
            tasks.spawn(async move {
                let deadline = Instant::now() + FINISH_WITHIN;
                loop {
                    match st.remove_vm(&id).await {
                        Ok(()) => return (id, true),
                        Err(true) => return (id, true), // it is gone, which is what was asked for
                        // Booting: it can be removed in a moment.
                        Err(false) if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(200)).await,
                        Err(false) => return (id, false),
                    }
                }
            });
        }
        let mut result = StopAllResult { stopped: vec![], failed: vec![], builds: builds.into_iter().collect() };
        while let Some(done) = tasks.join_next().await {
            match done {
                Ok((id, true)) => result.stopped.push(id),
                Ok((id, false)) => result.failed.push(id),
                Err(e) => tracing::error!(error = %e, "stopping a VM failed"),
            }
        }
        result.stopped.sort();
        result.failed.sort();
        result.builds.sort();
        result
    }

    /// Removes what a crash may have left: half-written artifacts, build work dirs, and work dirs
    /// of VMs that no longer exist (they have no saved spec). Volumes are never touched. To be
    /// called after [`Self::take_over_saved`], which stops the VMs that still use such a dir.
    pub async fn clean_leftovers(&self) {
        self.backups.clean_partial().await;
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
        let keep: HashSet<String> = match specs::load_all(&self.cfg.specs_dir).await {
            Ok(specs) => specs.into_iter().map(|s| s.req.id).collect(),
            Err(_) => return, // don't guess which work dirs belong to a VM
        };
        let Ok(mut entries) = tokio::fs::read_dir(&self.cfg.work_dir).await else { return };
        while let Ok(Some(e)) = entries.next_entry().await {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && !keep.contains(&name) {
                let _ = tokio::fs::remove_dir_all(e.path()).await;
                tracing::info!(vm = name, "removed the work dir of a VM that no longer exists");
            }
        }
    }
}

/// What a VM's root disk is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disk {
    /// A new copy of its image, or its build artifact.
    Fresh,
    /// The disk it already has (it was stopped, not removed).
    Keep,
}

fn stopped_info(info: &VmInfo) -> VmInfo {
    VmInfo { state: "stopped".into(), pid: None, ..info.clone() }
}

fn new_backup_id(volume: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{volume}-{}", now.as_millis())
}

async fn allow(links: &[ActiveLink]) {
    for l in links {
        if let Err(e) = network::allow_link(&l.from_tap, &l.to_tap, l.port).await {
            tracing::warn!(from = %l.from_tap, to = %l.to_tap, port = l.port, error = %format!("{e:#}"), "could not restore a link");
        } else {
            tracing::info!(from = %l.from_tap, to = %l.to_tap, port = l.port, target = %l.target, "link restored");
        }
    }
}

async fn revoke(links: &[ActiveLink]) {
    for l in links {
        let _ = network::revoke_link(&l.from_tap, &l.to_tap, l.port).await;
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
    /// Processes killed because the VM ran out of memory (0 also for an older guest agent).
    pub oom_kills: u64,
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

/// Asks the guest to write its cached file data to the disks. Best effort: an older guest agent
/// does not know it.
async fn guest_sync(ip: &str) {
    if guest_fetch(ip, "/sync", Duration::from_secs(10)).await.is_none() {
        tracing::debug!(ip, "the guest agent did not sync");
    }
}

/// `GET path` on the guest agent; returns the JSON body.
pub async fn guest_get(ip: &str, path: &str) -> Option<serde_json::Value> {
    guest_fetch(ip, path, Duration::from_secs(2)).await
}

async fn guest_fetch(ip: &str, path: &str, timeout: Duration) -> Option<serde_json::Value> {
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
    tokio::time::timeout(timeout, fetch).await.ok().flatten()
}

pub async fn guest_health(ip: &str) -> Option<GuestHealth> {
    let v = guest_get(ip, "/health").await?;
    Some(GuestHealth {
        app_active: v["app_active"].as_bool().unwrap_or(false),
        app_restarts: v["app_restarts"].as_u64().map(|n| n as u32),
        oom_kills: v["oom_kills"].as_u64().unwrap_or(0),
    })
}

/// Did Node stop with its "heap out of memory" error? Looks at the end of the VM's console.
pub async fn node_heap_exhausted(console: &Path) -> bool {
    const TAIL: u64 = 256 * 1024;
    let read = async {
        let mut f = tokio::fs::File::open(console).await?;
        let len = f.metadata().await?.len();
        f.seek(std::io::SeekFrom::Start(len.saturating_sub(TAIL))).await?;
        let mut buf = Vec::new();
        f.take(TAIL).read_to_end(&mut buf).await?;
        std::io::Result::Ok(buf)
    };
    read.await.is_ok_and(|b| String::from_utf8_lossy(&b).contains("JavaScript heap out of memory"))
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

    #[tokio::test]
    async fn a_node_heap_error_is_found_in_the_console() {
        let path = std::env::temp_dir().join(format!("ca-console-{}", std::process::id()));
        std::fs::write(&path, "x".repeat(300 * 1024) + "\nFATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory\n").unwrap();
        assert!(node_heap_exhausted(&path).await);
        std::fs::write(&path, "listening on 3000\n").unwrap();
        assert!(!node_heap_exhausted(&path).await);
        std::fs::remove_file(&path).unwrap();
        assert!(!node_heap_exhausted(&path).await);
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
    fn durable_vms_back_off_when_they_keep_failing() {
        let secs: Vec<u64> = (0..9).map(|n| restart_backoff(n).as_secs()).collect();
        assert_eq!(secs, vec![0, 2, 4, 8, 16, 32, 64, 120, 120]);
    }

    fn test_state() -> AppState {
        let dir = std::env::temp_dir();
        AppState::new(Config {
            listen: "127.0.0.1:0".into(),
            firecracker_bin: dir.clone(),
            kernel: dir.clone(),
            base_rootfs: dir.clone(),
            work_dir: dir.join("ca-test-vms"),
            images_dir: dir.join("ca-test-images"),
            artifacts_dir: dir.join("ca-test-artifacts"),
            volumes_dir: dir.join("ca-test-volumes"),
            backups_dir: dir.join("ca-test-backups"),
            specs_dir: dir.join("ca-test-specs"),
            stop_grace: Duration::from_secs(1),
            guest_agent_bin: None,
            boot_args: String::new(),
            nameserver: "1.1.1.1".into(),
            protected_ports: vec![],
        })
    }

    #[tokio::test]
    async fn reserve_honours_the_preferred_index_and_attached_volumes() {
        let st = test_state();
        let vol = vec!["shop-postgres".to_string()];
        assert_eq!(st.reserve("shop-postgres", Some(7), &vol).await, Ok(7), "the old IP is kept");
        assert_eq!(st.reserve("app-1", Some(7), &[]).await, Ok(1), "index 7 is taken: the first free one");
        assert!(matches!(st.reserve("other", None, &vol).await, Err(ReserveError::VolumeBusy(_))));
        assert!(matches!(st.reserve("app-1", None, &[]).await, Err(ReserveError::Exists(_))));

        // A failed boot gives the index and the volume back.
        st.release("shop-postgres", 7, None).await;
        assert_eq!(st.reserve("again", None, &vol).await, Ok(2));
        assert_eq!(st.reserve("next", Some(7), &[]).await, Ok(7));
    }

    #[tokio::test]
    async fn one_operation_at_a_time_on_a_volume() {
        let st = test_state();
        drop(st.claim_volume("kept").await.unwrap_or_else(|_| panic!("free")));
        // Nothing can attach it meanwhile, and a second operation waits.
        assert!(matches!(st.reserve("shop-postgres", None, &["kept".into()]).await, Err(ReserveError::VolumeBusy(_))));
        let wait = tokio::time::timeout(Duration::from_millis(250), st.claim_volume("kept")).await;
        assert!(wait.is_err(), "waits for the first one");
        st.inner.lock().await.volumes_in_use.remove("kept");
        assert!(st.claim_volume("kept").await.is_ok());

        // A VM that is booting can't be paused or stopped.
        st.reserve("app-1", None, &["files".into()]).await.unwrap();
        assert!(matches!(st.claim_volume("files").await, Err(OpError::Conflict(_))));
        assert!(matches!(st.stop_vm("app-1").await, Err(OpError::Conflict(_))));
        assert!(matches!(st.stop_vm("nope").await, Err(OpError::NotFound(_))));
        assert!(matches!(st.start_vm("nope").await, Err(OpError::NotFound(_))));
    }

    #[tokio::test]
    async fn a_vm_created_again_waits_until_the_old_one_is_completely_removed() {
        let st = test_state();
        let id = "ca-storage";
        let vol = vec![id.to_string()];
        let work_dir = std::env::temp_dir().join(format!("ca-test-removal-{}", std::process::id()));
        std::fs::create_dir_all(&work_dir).unwrap();

        // A durable VM that is down, on index 2.
        st.reserve(id, Some(2), &vol).await.unwrap();
        let req: CreateVmRequest = serde_json::from_value(serde_json::json!({
            "id": id, "kind": "service", "port": 3900, "durable": true,
            "volumes": [{ "volume": id, "mount": "/data" }],
        }))
        .unwrap();
        let info = VmInfo {
            id: id.into(),
            kind: WorkloadKind::Service,
            index: 2,
            tap: "ca-test-no-tap".into(),
            host_ip: "172.16.2.1".into(),
            guest_ip: "172.16.2.2".into(),
            guest_mac: String::new(),
            port: Some(3900),
            pid: None,
            state: "restarting".into(),
            work_dir: work_dir.to_string_lossy().into_owned(),
            durable: true,
            volumes: vol.clone(),
            restarts: 0,
        };
        {
            let mut inner = st.inner.lock().await;
            inner.booting.remove(id);
            inner.down.insert(id.into(), DownVm::new(info, req, 0, None));
        }

        let removal = st.begin_removal(id).await.unwrap_or_else(|_| panic!("it is there"));
        // While it shuts down, nothing of it can be taken.
        assert!(matches!(st.reserve(id, Some(2), &vol).await, Err(ReserveError::Exists(_))));
        assert!(matches!(st.reserve("other", None, &vol).await, Err(ReserveError::VolumeBusy(_))));
        assert_ne!(st.reserve("app-1", Some(2), &[]).await, Ok(2), "its index is still in use");

        // Creating it again, attaching its volume and a second delete all wait.
        let short = Duration::from_millis(250);
        assert!(tokio::time::timeout(short, st.wait_until_free(id, &[])).await.is_err());
        assert!(tokio::time::timeout(short, st.wait_until_free("other", &vol)).await.is_err());
        assert!(tokio::time::timeout(short, st.remove_vm(id)).await.is_err());
        st.wait_until_free("unrelated", &[]).await;

        let again = tokio::spawn({
            let (st, vol, work_dir) = (st.clone(), vol.clone(), work_dir.clone());
            async move {
                st.wait_until_free(id, &vol).await;
                assert!(!work_dir.exists(), "the old VM's files are gone before the new one starts");
                st.reserve(id, Some(2), &vol).await
            }
        });
        tokio::time::sleep(short).await;
        assert!(!again.is_finished());
        st.finish_removal(removal).await;
        assert_eq!(again.await.unwrap(), Ok(2), "same id, IP and volume");

        st.release(id, 2, None).await;
        let inner = st.inner.lock().await;
        assert!(inner.removing.is_empty() && inner.busy.is_empty() && inner.volumes_in_use.is_empty());
        drop(inner);
        assert_eq!(st.remove_vm(id).await, Err(true), "no such VM any more");
    }

    /// A state with its own directories.
    fn scratch_state(name: &str) -> AppState {
        let dir = std::env::temp_dir().join(format!("ca-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = (*test_state().cfg).clone();
        (cfg.work_dir, cfg.specs_dir) = (dir.join("vms"), dir.join("specs"));
        std::fs::create_dir_all(&cfg.work_dir).unwrap();
        AppState::new(cfg)
    }

    fn request(v: serde_json::Value) -> CreateVmRequest {
        serde_json::from_value(v).unwrap()
    }

    async fn save_spec(st: &AppState, req: &CreateVmRequest, index: u8, state: &str, process: Option<(u32, u64)>) {
        let (pid, started) = process.unzip();
        let spec = specs::SavedSpec { req: req.clone(), index, restarts: 0, state: state.into(), pid, started };
        specs::save(&st.cfg.specs_dir, &spec).await.unwrap();
    }

    /// A process that looks like the Firecracker of VM `id`, and its API, which says `Paused`
    /// until it is asked to resume.
    async fn fake_firecracker(st: &AppState, id: &str) -> (tokio::process::Child, u64) {
        let dir = st.cfg.work_dir.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("firecracker.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            let mut state = "Paused";
            while let Ok((mut c, _)) = listener.accept().await {
                let mut buf = [0; 4096];
                let n = c.read(&mut buf).await.unwrap();
                if buf[..n].starts_with(b"PATCH") {
                    state = "Running";
                }
                let body = format!("{{\"state\":\"{state}\"}}");
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        let child = tokio::process::Command::new("sh")
            .arg0("firecracker")
            .args(["-c", "read forever", "--api-sock"])
            .arg(&socket)
            .stdin(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        for _ in 0..100 {
            if firecracker::find_orphans(&st.cfg.work_dir).iter().any(|(p, _)| *p == pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (child, firecracker::start_time(pid).unwrap())
    }

    #[tokio::test]
    async fn saved_vms_are_taken_over_or_booted_again_and_others_are_stopped() {
        let st = scratch_state("restore");
        let app = |id: &str| {
            request(serde_json::json!({ "id": id, "port": 8000, "links": [{ "vm": "shop-postgres", "port": 5432 }],
                                        "volumes": [{ "volume": format!("{id}-data"), "mount": "/data" }] }))
        };
        let db = request(serde_json::json!({ "id": "shop-postgres", "kind": "service", "port": 5432, "durable": true }));
        let (_db, db_started) = fake_firecracker(&st, "shop-postgres").await;
        let (_app, app_started) = fake_firecracker(&st, "shop-1").await;
        let (mut other, _) = fake_firecracker(&st, "build-1.build").await;
        save_spec(&st, &db, 2, "running", Some((_db.id().unwrap(), db_started))).await;
        save_spec(&st, &app("shop-1"), 3, "running", Some((_app.id().unwrap(), app_started))).await;
        // Its process id was given to another process: this test.
        save_spec(&st, &app("crashed"), 4, "running", Some((std::process::id(), 1))).await;
        std::fs::create_dir_all(st.cfg.work_dir.join("crashed")).unwrap();
        std::fs::write(st.cfg.work_dir.join("crashed/rootfs.ext4"), "disk").unwrap();
        save_spec(&st, &app("no-disk"), 5, "running", None).await;
        save_spec(&st, &app("parked"), 6, "stopped", None).await;

        assert_eq!(st.take_over_saved().await.unwrap(), Restored { running: 2, down: 1 });
        tokio::time::timeout(Duration::from_secs(5), other.wait()).await.expect("a VM that is not saved is stopped").unwrap();

        let mut inner = st.inner.lock().await;
        assert!(!inner.vms.get_mut("shop-1").unwrap().vm.has_exited());
        assert!(!inner.vms["shop-1"].vm.is_paused().await.unwrap(), "a pause that was cut off is ended");
        assert_eq!(inner.vms["shop-1"].info.guest_ip, "172.16.3.2");
        assert_eq!(inner.down["crashed"].info.state, "restarting");
        assert!(inner.parked.contains_key("parked") && !inner.exists("no-disk"));
        assert_eq!(inner.used_indexes, HashSet::from([2, 3, 4, 6]));
        let volumes: BTreeSet<&str> = inner.volumes_in_use.keys().map(String::as_str).collect();
        assert_eq!(volumes, BTreeSet::from(["crashed-data", "shop-1-data"]), "a stopped VM holds no volume");
        assert_eq!(inner.needed_first(&inner.down["crashed"]), [Dependency::Running("172.16.2.2".into(), 5432)]);
        drop(inner);
        assert_eq!(st.active_links().await, [("fc-tap3".to_string(), "fc-tap2".to_string(), 5432)]);

        // The host agent ends again: the VMs do not.
        drop(st);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(firecracker::start_time(_app.id().unwrap()).is_some(), "still running");
    }

    #[tokio::test]
    async fn the_kill_switch_removes_everything_and_nothing_is_saved() {
        let st = scratch_state("stop-all");
        let (mut child, started) = fake_firecracker(&st, "web-1").await;
        let req = |id: &str| request(serde_json::json!({ "id": id, "port": 8000 }));
        save_spec(&st, &req("web-1"), 200, "running", Some((child.id().unwrap(), started))).await;
        save_spec(&st, &req("parked"), 201, "stopped", None).await;
        st.take_over_saved().await.unwrap();
        // One that is booting is removed as soon as it is up.
        st.reserve("booting", Some(202), &["files".into()]).await.unwrap();
        let later = st.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            later.release("booting", 202, None).await;
        });

        let done = st.stop_all().await;
        assert_eq!(done, StopAllResult { stopped: vec!["booting".into(), "parked".into(), "web-1".into()], ..Default::default() });
        tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("killed").unwrap();
        assert!(specs::load_all(&st.cfg.specs_dir).await.unwrap().is_empty(), "a later host agent starts nothing");
        let inner = st.inner.lock().await;
        assert!(inner.vms.is_empty() && inner.parked.is_empty() && inner.used_indexes.is_empty() && inner.volumes_in_use.is_empty());
    }

    #[tokio::test]
    async fn an_app_that_is_down_waits_for_its_database_and_is_given_up_in_the_end() {
        let st = test_state();
        let info = |spec: &specs::SavedSpec| st.saved_info(spec);
        let down = |v: serde_json::Value, index| {
            let spec = specs::SavedSpec { req: request(v), index, restarts: 0, state: "running".into(), pid: None, started: None };
            DownVm::new(info(&spec), spec.req, 0, None)
        };
        let mut inner = Inner::default();
        let mut app = down(serde_json::json!({ "id": "app", "links": [{ "vm": "db", "port": 5432 }] }), 3);
        let mut db = down(serde_json::json!({ "id": "db", "kind": "service", "durable": true }), 2);
        assert!(inner.needed_first(&app).is_empty(), "a database that no longer exists is not waited for");
        (app.failures, db.failures) = (APP_BOOT_ATTEMPTS, 100);
        assert!(app.given_up() && !db.given_up(), "databases are always tried again");
        inner.down.insert("db".into(), db);
        assert_eq!(inner.needed_first(&app), [Dependency::Down]);
        app.since = Instant::now().checked_sub(WAIT_FOR_DATABASES).unwrap();
        assert!(inner.needed_first(&app).is_empty(), "not for ever");
    }

    #[test]
    fn last_lines_keeps_the_tail() {
        assert_eq!(last_lines("a\nb\nc", 2), vec!["b", "c"]);
        assert_eq!(last_lines("", 2), Vec::<String>::new());
    }
}
