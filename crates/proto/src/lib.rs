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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    pub vm: VmInfo,
    pub internal_url: String,
    pub public_url: Option<String>,
    pub services: Vec<ServiceStatus>,
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: String,
    pub manifest: Manifest,
    pub deployment: Option<Deployment>,
}
