//! Wire types shared between the control plane (`api`), the host agent, the CLI and the MCP server.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use analyzer::{Manifest, ServiceKind};

/// Service credentials are generated before the VM (and so its gateway IP) exists.
/// The host agent replaces this placeholder with the VM's gateway IP, which is where
/// host-run services such as the shared Postgres are reachable from inside the VM.
pub const HOST_GATEWAY_PLACEHOLDER: &str = "__HOST_GATEWAY__";

// ---------------------------------------------------------------- host agent API

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateVmRequest {
    /// Lowercase letters, digits and `-`, at most 48 characters.
    pub id: String,
    #[serde(default = "default_vcpus")]
    pub vcpus: u8,
    #[serde(default = "default_mem_mib")]
    pub mem_mib: u32,
    /// Directory on the host whose contents are copied to `/app` inside the VM.
    #[serde(default)]
    pub app_dir: Option<String>,
    #[serde(default)]
    pub start_command: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

fn default_vcpus() -> u8 {
    1
}

fn default_mem_mib() -> u32 {
    512
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmInfo {
    pub id: String,
    pub index: u8,
    pub tap: String,
    pub host_ip: String,
    pub guest_ip: String,
    pub guest_mac: String,
    pub port: Option<u16>,
    pub pid: Option<u32>,
    pub state: String,
    pub work_dir: String,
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
    #[serde(default)]
    pub start_command: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub vcpus: Option<u8>,
    #[serde(default)]
    pub mem_mib: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub kind: ServiceKind,
    pub ready: bool,
    /// Env var names injected (never the secret values), or why the service is pending.
    pub detail: String,
}

/// Lifecycle of one deploy attempt.
/// `queued -> provisioning -> booting -> running`, or `failed` at any step.
/// A running deployment becomes `stopped` when it is stopped or replaced by a newer one;
/// a queued one becomes `cancelled` when a newer deploy or a stop comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    Queued,
    Provisioning,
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
        !matches!(self, Self::Queued | Self::Provisioning | Self::Booting)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Also the VM id on the host, e.g. `hello-1765720000123`.
    pub id: String,
    pub project: String,
    pub status: DeploymentStatus,
    /// Why it failed, when `status` is `failed`.
    pub error: Option<String>,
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
