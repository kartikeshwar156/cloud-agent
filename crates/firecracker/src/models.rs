//! Request bodies for the Firecracker API (see `firecracker_spec-v1.18.0.yaml` in the release).

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct MachineConfig {
    pub vcpu_count: u8,
    pub mem_size_mib: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct BootSource {
    pub kernel_image_path: String,
    pub boot_args: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Drive {
    pub drive_id: String,
    pub path_on_host: String,
    pub is_root_device: bool,
    pub is_read_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkInterface {
    pub iface_id: String,
    pub guest_mac: String,
    pub host_dev_name: String,
}

/// Host side is a Unix socket; connect to it and send `CONNECT <port>\n` to reach a guest port.
#[derive(Debug, Clone, Serialize)]
pub struct Vsock {
    pub guest_cid: u32,
    pub uds_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstanceAction {
    pub action_type: ActionType,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub enum ActionType {
    InstanceStart,
    SendCtrlAltDel,
    FlushMetrics,
}

/// Body for `PATCH /vm`.
#[derive(Debug, Clone, Serialize)]
pub struct VmState {
    pub state: VmStateKind,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub enum VmStateKind {
    Paused,
    Resumed,
}

/// Body for `PUT /snapshot/create` (the VM must be paused).
#[derive(Debug, Clone, Serialize)]
pub struct SnapshotCreate {
    pub snapshot_type: SnapshotType,
    pub snapshot_path: String,
    pub mem_file_path: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub enum SnapshotType {
    Full,
    Diff,
}

/// Body for `PUT /snapshot/load` (on a fresh Firecracker process, before any other config).
#[derive(Debug, Clone, Serialize)]
pub struct SnapshotLoad {
    pub snapshot_path: String,
    pub mem_backend: MemBackend,
    pub resume_vm: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemBackend {
    pub backend_type: &'static str,
    pub backend_path: String,
}
