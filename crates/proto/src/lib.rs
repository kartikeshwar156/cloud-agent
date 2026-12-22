//! Wire types shared between the control plane (`api`), the host agent, the CLI and the MCP server.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use analyzer::{Manifest, ServiceKind};

/// Service credentials are generated before the VM (and so its gateway IP) exists.
/// The host agent replaces this placeholder with the VM's gateway IP, which is where
/// host-run services such as the shared Postgres are reachable from inside the VM.
pub const HOST_GATEWAY_PLACEHOLDER: &str = "__HOST_GATEWAY__";

/// What a VM runs; decides its health check and whether it gets a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadKind {
    /// Listens on a port and gets a URL. Healthy when the port accepts connections.
    #[default]
    Web,
    /// Background process, no port. Healthy when `ca-app` stays up without restarting.
    Worker,
    /// A project's database (or other service): listens on `port` for the project's own app
    /// VMs only (see [`CreateVmRequest::links`]), gets no URL. Healthy when the port accepts
    /// connections and the image's start script has written [`SERVICE_READY_FILE`].
    Service,
}

/// A service image's start script creates this file inside the VM once it accepts clients
/// (e.g. Postgres has created the database and the user). The guest agent reports it.
pub const SERVICE_READY_FILE: &str = "/run/ca-ready";

impl WorkloadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Worker => "worker",
            Self::Service => "service",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "web" => Some(Self::Web),
            "worker" => Some(Self::Worker),
            "service" => Some(Self::Service),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- host agent API

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateVmRequest {
    /// Lowercase letters, digits and `-`, at most 48 characters.
    pub id: String,
    #[serde(default)]
    pub kind: WorkloadKind,
    #[serde(default = "default_vcpus")]
    pub vcpus: u8,
    #[serde(default = "default_mem_mib")]
    pub mem_mib: u32,
    /// Runtime image to boot, e.g. `python312` for `$CA_IMAGES_DIR/python312.ext4`.
    /// None: the base rootfs (`CA_BASE_ROOTFS`).
    #[serde(default)]
    pub image: Option<String>,
    /// A successful build (its id from `POST /builds`) to boot instead of an image. The app and
    /// its dependencies are already in it, so `app_dir` is not copied again.
    #[serde(default)]
    pub artifact: Option<String>,
    /// Directory on the host whose contents are copied to `/app` inside the VM.
    #[serde(default)]
    pub app_dir: Option<String>,
    #[serde(default)]
    pub start_command: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// For databases. The host agent saves the spec and keeps the VM: it boots it again when
    /// it exits and when the host agent starts, always with the same network index (so the
    /// same IP), and stops it gracefully. Removed only by `DELETE /vms/{id}`.
    #[serde(default)]
    pub durable: bool,
    /// Volumes (made with `POST /volumes`) to attach and mount inside the VM. A volume is
    /// attached to at most one VM at a time and outlives it.
    #[serde(default)]
    pub volumes: Vec<VolumeMount>,
    /// VMs this one may open TCP connections to (an app to its database). All other traffic
    /// between VMs is blocked. The rules go away with either VM.
    #[serde(default)]
    pub links: Vec<VmLink>,
    /// Network index (1..=254) to use if it is free; another one otherwise. Keeps a database
    /// VM that had to be created again on its old IP.
    #[serde(default)]
    pub index: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeMount {
    /// Volume id.
    pub volume: String,
    /// Absolute mount point inside the VM, e.g. `/var/lib/ca-data`.
    pub mount: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmLink {
    /// The VM to connect to (it must exist on the same host).
    pub vm: String,
    pub port: u16,
}

/// `POST /volumes`: a persistent disk (sparse ext4 file on the host). Creating one that
/// exists returns it unchanged.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeRequest {
    /// Same rules as a VM id.
    pub id: String,
    #[serde(default = "default_volume_mib")]
    pub size_mib: u32,
}

fn default_volume_mib() -> u32 {
    1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub id: String,
    pub size_mib: u32,
    /// Filesystem UUID; the VM mounts it by UUID.
    pub uuid: String,
    pub path: String,
    /// The VM it is attached to now, if any.
    #[serde(default)]
    pub attached_to: Option<String>,
    pub created_at_unix: u64,
}

/// `POST /volumes/{id}/resize`: volumes only grow. The VM using it is stopped meanwhile and
/// then booted again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResizeVolumeRequest {
    pub size_mib: u32,
}

/// `POST /backups` on the host agent: copy a volume now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBackupRequest {
    pub volume: String,
    /// `manual`, `daily` or `pre-restore`.
    pub reason: String,
}

/// A copy of a volume, kept in the host's backup directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupInfo {
    /// `<volume>-<unix millis>`
    pub id: String,
    pub volume: String,
    /// `manual`, `daily`, or `pre-restore` (made just before a restore replaced the data).
    pub reason: String,
    /// Size of the volume.
    pub size_mib: u32,
    /// Disk space the copy really uses.
    pub stored_bytes: u64,
    /// How long the VM was paused for the copy; 0 if the volume was not in use.
    pub paused_ms: u64,
    pub created_at_unix: u64,
    /// Filesystem UUID; a restored volume is mounted by it.
    pub uuid: String,
}

/// `POST /backups/{id}/restore`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreResult {
    pub restored: BackupInfo,
    /// The data that was replaced, in case the restore was a mistake. None: the volume did not
    /// exist any more.
    pub previous: Option<BackupInfo>,
    /// The VM that was stopped for it and is booted again.
    pub restarted_vm: Option<String>,
}

fn default_vcpus() -> u8 {
    1
}

fn default_mem_mib() -> u32 {
    512
}

/// `POST /builds`: boot a throwaway VM from a runtime image with the app in `/app`, run the
/// build command (installs dependencies), and keep its disk as the artifact for a deploy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRequest {
    /// Same rules as a VM id. A deploy boots the artifact with `CreateVmRequest.artifact = id`.
    pub id: String,
    #[serde(default)]
    pub image: Option<String>,
    pub app_dir: String,
    /// Run with bash in `/app`, e.g. `pip install -r requirements.txt`.
    pub command: String,
    #[serde(default = "default_build_vcpus")]
    pub vcpus: u8,
    #[serde(default = "default_build_mem_mib")]
    pub mem_mib: u32,
    #[serde(default = "default_build_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_build_vcpus() -> u8 {
    2
}

fn default_build_mem_mib() -> u32 {
    2048
}

fn default_build_timeout_secs() -> u64 {
    900
}

/// The outcome of a build. A failing build command is `ok: false` with the log, not an HTTP
/// error; HTTP errors mean the build could not be run at all.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildResult {
    pub id: String,
    pub ok: bool,
    /// Exit code of the build command; None if it never reported one (timeout, VM crash).
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    /// Output of the build command (last 1000 lines), or the VM console if it never ran.
    pub log: Vec<String>,
    /// Why the build failed, in one line.
    pub error: Option<String>,
}

/// `GET /vms/{id}/ready`: one health probe, checked from the host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadyResponse {
    pub id: String,
    /// Web: the app port accepts TCP connections from the host.
    /// Worker: the guest agent reports `ca-app` active.
    pub ready: bool,
    /// The Firecracker process is gone; the VM will never become ready.
    pub exited: bool,
    /// How often systemd restarted the app (from the guest agent, when it answers).
    pub app_restarts: Option<u32>,
    /// The app ran out of memory at least once since the VM booted.
    #[serde(default)]
    pub out_of_memory: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmInfo {
    pub id: String,
    #[serde(default)]
    pub kind: WorkloadKind,
    pub index: u8,
    pub tap: String,
    pub host_ip: String,
    pub guest_ip: String,
    pub guest_mac: String,
    pub port: Option<u16>,
    pub pid: Option<u32>,
    /// `running`, `exited`, `paused`, `restarting` (it is down and will be booted again: a
    /// database that stopped, or any VM after a reboot), or `stopped` (by `POST /vms/{id}/stop`; it keeps its disk and IP).
    pub state: String,
    pub work_dir: String,
    #[serde(default)]
    pub durable: bool,
    /// Attached volume ids.
    #[serde(default)]
    pub volumes: Vec<String>,
    /// How often the host agent booted this VM again after it stopped.
    #[serde(default)]
    pub restarts: u32,
}

/// What the kill switch did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAllResult {
    /// VM ids. Their volumes are kept.
    pub stopped: Vec<String>,
    /// VMs that could not be stopped in time (they kept booting).
    pub failed: Vec<String>,
    /// Builds that were ended.
    pub builds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotInfo {
    pub snapshot_path: String,
    pub mem_file_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsResponse {
    pub id: String,
    pub lines: Vec<String>,
}

// ---------------------------------------------------------------- control plane API

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    /// Absolute path of the project on the (single, for now) host.
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeployRequest {
    /// `web` (default) or `worker` (no port, no URL).
    #[serde(default)]
    pub kind: Option<WorkloadKind>,
    #[serde(default)]
    pub start_command: Option<String>,
    /// Overrides the detected build command; `""` skips the build.
    #[serde(default)]
    pub build_command: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    /// CPUs and memory of the app's VM. Kept for the project's later deploys.
    #[serde(default)]
    pub vcpus: Option<u8>,
    #[serde(default)]
    pub mem_mib: Option<u32>,
}

/// A project's service as `GET /projects/{name}/services` shows it. Never contains a password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceInfo {
    pub kind: ServiceKind,
    /// `vm` (its own database VM) or `shared` (a role on the shared server).
    pub mode: String,
    pub ready: bool,
    pub detail: String,
    /// Added with `POST /projects/{name}/services`, not detected in the code.
    pub requested: bool,
    /// The database VM's id, host, address and state (`running`, `restarting`, `missing`, ...).
    pub vm: Option<String>,
    pub host: Option<String>,
    pub address: Option<String>,
    pub state: Option<String>,
    pub image: Option<String>,
    pub volume: Option<String>,
    pub size_mib: Option<u32>,
    /// Env var names the app gets.
    pub env: Vec<String>,
    /// The connection URL with the password masked, e.g. `postgres://app_shop:****@172.16.3.2:5432/app_shop`.
    pub connection: Option<String>,
}

/// `POST /projects/{name}/services`: provision a service now, also one the analyzer did not
/// detect (it is then provisioned on every deploy, too).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddServiceRequest {
    pub kind: ServiceKind,
}

/// `PUT /projects/{name}/volume`: a persistent disk for the app, kept across deploys.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppVolumeRequest {
    /// Where the app sees it, e.g. `/data`.
    pub mount: String,
    #[serde(default = "default_volume_mib")]
    pub size_mib: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppVolumeInfo {
    pub volume: String,
    pub mount: String,
    pub size_mib: u32,
    pub host: String,
    /// The app VM that has it mounted now. None: deploy to mount it.
    pub attached_to: Option<String>,
}

/// `PUT /projects/{name}/storage`: a private bucket (S3-compatible) for the app's files.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StorageRequest {
    /// The most it may hold. None: unchanged, or the default for a new bucket.
    #[serde(default)]
    pub limit_mib: Option<u32>,
}

/// A project's bucket. Never contains the secret key: only the app gets it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageInfo {
    pub bucket: String,
    pub ready: bool,
    pub detail: String,
    /// Added by hand, not detected in the code.
    pub requested: bool,
    /// Where the app reaches it (`S3_ENDPOINT`).
    pub endpoint: String,
    /// Where browsers reach it (`S3_PUBLIC_ENDPOINT`): upload and download links are made with it.
    pub public_endpoint: String,
    pub region: String,
    pub limit_mib: u32,
    /// None: the storage VM does not answer.
    pub used_bytes: Option<u64>,
    pub files: Option<u64>,
    /// Env var names the app gets.
    pub env: Vec<String>,
    /// The storage VM all projects of the host share, and its state.
    pub vm: String,
    pub state: String,
    pub host: String,
}

/// `POST /projects/{name}/services/{kind}/resize` and `POST /projects/{name}/volume/resize`
pub type ResizeRequest = ResizeVolumeRequest;

/// `POST /projects/{name}/backups`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectBackupRequest {
    /// A service kind (`postgres`, ...) or `volume` (the app's disk). None: everything.
    #[serde(default)]
    pub source: Option<String>,
}

/// A backup as the control plane shows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectBackup {
    /// The service kind it is a copy of, or `volume` for the app's disk.
    pub source: String,
    pub host: String,
    #[serde(flatten)]
    pub backup: BackupInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub kind: ServiceKind,
    pub ready: bool,
    /// Env var names injected (never the secret values), or why the service is pending.
    pub detail: String,
}

/// Lifecycle of one deploy attempt.
/// `queued -> provisioning -> building -> booting -> running`, or `failed` at any step.
/// `building` is skipped when the app has nothing to install. `booting` lasts until the health
/// check passes.
/// A running deployment becomes `stopped` when it is stopped or replaced by a newer one;
/// a queued one becomes `cancelled` when a newer deploy or a stop comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    Queued,
    Provisioning,
    Building,
    Booting,
    Running,
    Failed,
    Stopped,
    Cancelled,
}

impl DeploymentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Provisioning => "provisioning",
            Self::Building => "building",
            Self::Booting => "booting",
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => Self::Queued,
            "provisioning" => Self::Provisioning,
            "building" => Self::Building,
            "booting" => Self::Booting,
            "running" => Self::Running,
            "failed" => Self::Failed,
            "stopped" => Self::Stopped,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    /// No further transitions happen on their own (a running app stays running).
    pub fn is_settled(self) -> bool {
        !self.in_progress()
    }

    /// A worker is (or will be) moving it forward.
    pub fn in_progress(self) -> bool {
        matches!(self, Self::Queued | Self::Provisioning | Self::Building | Self::Booting)
    }

    /// All statuses a deploy job moves through before it settles.
    pub const IN_PROGRESS: [Self; 4] = [Self::Queued, Self::Provisioning, Self::Building, Self::Booting];
}

/// What the build step of a deployment did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildSummary {
    pub image: Option<String>,
    pub command: String,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Also the VM id on the host, e.g. `hello-1765720000123`.
    pub id: String,
    pub project: String,
    pub kind: WorkloadKind,
    pub status: DeploymentStatus,
    /// Why it failed, when `status` is `failed`.
    pub error: Option<String>,
    /// Machine-readable reason, e.g. `build_failed`, `health_check_failed` (see `ErrorCode`).
    pub error_code: Option<String>,
    /// A problem of a deployment that still runs, e.g. it ran out of memory and was restarted.
    #[serde(default)]
    pub warning: Option<String>,
    /// Size of its VM.
    #[serde(default)]
    pub mem_mib: Option<u32>,
    #[serde(default)]
    pub vcpus: Option<u8>,
    /// Set when the deployment ran a build step.
    pub build: Option<BuildSummary>,
    pub host: Option<String>,
    pub vm: Option<VmInfo>,
    pub internal_url: Option<String>,
    pub public_url: Option<String>,
    pub services: Vec<ServiceStatus>,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: String,
    pub manifest: Manifest,
    /// The deployment currently serving the app, if any.
    pub deployment: Option<Deployment>,
}

/// Which log of a deployment to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    /// The VM console: kernel, systemd and the app's output. Live while the VM exists.
    #[default]
    Runtime,
    /// Output of the build command.
    Build,
    /// What the deploy pipeline did, step by step.
    Deploy,
}

impl LogKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::Build => "build",
            Self::Deploy => "deploy",
        }
    }
}

/// `GET /projects/{name}/logs?kind=runtime|build|deploy[&deployment=ID]`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentLogs {
    /// The deployment the lines belong to.
    pub id: String,
    pub kind: LogKind,
    /// `live` (read from the VM now) or `stored` (kept by the control plane).
    pub source: String,
    pub lines: Vec<String>,
}

/// Body of every error response of the control plane.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
    /// Stable machine-readable code (see `ErrorCode`).
    pub code: String,
    /// What to do about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Error codes of the control plane, for API errors and for failed deployments.
pub mod error_code {
    // The caller must supply something (CLI exit code 2).
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const NO_START_COMMAND: &str = "no_start_command";
    // Not found / conflicts.
    pub const NOT_FOUND: &str = "not_found";
    pub const CONFLICT: &str = "conflict";
    pub const UNAUTHORIZED: &str = "unauthorized";
    // Failed deployments.
    pub const BUILD_FAILED: &str = "build_failed";
    pub const BOOT_FAILED: &str = "boot_failed";
    pub const HEALTH_CHECK_FAILED: &str = "health_check_failed";
    /// The app did not become healthy because it ran out of memory.
    pub const OUT_OF_MEMORY: &str = "out_of_memory";
    pub const NO_CAPACITY: &str = "no_capacity";
    /// The runtime image the app needs is not installed on the host (an operator fix).
    pub const IMAGE_MISSING: &str = "image_missing";
    /// A database VM did not start or did not become ready.
    pub const SERVICE_FAILED: &str = "service_failed";
    pub const VM_LOST: &str = "vm_lost";
    pub const DEPLOY_FAILED: &str = "deploy_failed";
    pub const INTERNAL: &str = "internal";

    /// Codes that mean "the request needs more input", as opposed to "it failed".
    pub fn needs_input(code: &str) -> bool {
        matches!(code, INVALID_REQUEST | NO_START_COMMAND)
    }
}
