//! Talks to Firecracker the same way the curl scripts in `Notes/Scripts/FireCracker_API_Start.txt`
//! do: HTTP requests over the API Unix socket.
//!
//! Next steps (see README): run Firecracker under the `jailer`, add a vsock device,
//! restore from snapshots for fast cold starts.

mod client;
mod models;
mod vm;

pub use client::Client;
pub use models::*;
pub use vm::{find_orphans, spawn_and_boot, stop_orphan, NetSpec, RunningVm, VmSpec, DEFAULT_BOOT_ARGS};
