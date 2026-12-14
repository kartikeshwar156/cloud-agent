//! Picks a host for a new VM. With one machine this is trivial; it exists so the control plane
//! already talks to "a host chosen by the scheduler" rather than a hard-coded URL.
//!
//! Next steps: hosts register and heartbeat with real free CPU/RAM, bin-packing, regions,
//! anti-affinity for replicas, draining a host for maintenance.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    /// Base URL of the host agent, e.g. `http://127.0.0.1:7070`.
    pub agent_url: String,
    pub max_vms: u32,
    pub running_vms: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Scheduler {
    hosts: Vec<Host>,
}

impl Scheduler {
    pub fn new(hosts: Vec<Host>) -> Self {
        Self { hosts }
    }

    /// Least-loaded host that still has room.
    pub fn pick(&self) -> Option<&Host> {
        self.hosts
            .iter()
            .filter(|h| h.running_vms < h.max_vms)
            .min_by(|a, b| {
                let load = |h: &Host| h.running_vms as f64 / h.max_vms.max(1) as f64;
                load(a).total_cmp(&load(b))
            })
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn get(&self, host_name: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.name == host_name)
    }

    /// Replace the running-VM count with what the host agent actually reports.
    pub fn set_running(&mut self, host_name: &str, running_vms: u32) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.name == host_name) {
            h.running_vms = running_vms;
        }
    }

    pub fn record_start(&mut self, host_name: &str) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.name == host_name) {
            h.running_vms += 1;
        }
    }

    pub fn record_stop(&mut self, host_name: &str) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.name == host_name) {
            h.running_vms = h.running_vms.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, max: u32, running: u32) -> Host {
        Host {
            name: name.into(),
            agent_url: String::new(),
            max_vms: max,
            running_vms: running,
        }
    }

    #[test]
    fn picks_least_loaded_host_with_room() {
        let s = Scheduler::new(vec![host("a", 10, 9), host("b", 10, 2), host("c", 2, 2)]);
        assert_eq!(s.pick().unwrap().name, "b");
    }

    #[test]
    fn full_hosts_are_never_picked() {
        let mut s = Scheduler::new(vec![host("a", 2, 0)]);
        s.record_start("a");
        s.record_start("a");
        assert!(s.pick().is_none());
        s.set_running("a", 1);
        assert_eq!(s.pick().unwrap().name, "a");
        s.record_stop("a");
        s.record_stop("a");
        assert_eq!(s.get("a").unwrap().running_vms, 0, "stop never underflows");
    }
}
