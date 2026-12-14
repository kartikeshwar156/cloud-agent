//! Host networking for microVMs, automated from `Notes/Scripts/FireCracker_API_Start.txt`.
//!
//! Each VM `i` (1..=254) gets its own /30:
//!   tap `fc-tap{i}`  host 172.16.i.1  guest 172.16.i.2  MAC 06:00:AC:10:{i:02X}:02
//! The Firecracker CI rootfs runs `fcnet-setup.sh`, which derives the guest IP from the MAC,
//! so the MAC and the tap IP have to match exactly like this.
//!
//! Shells out to `ip` and `iptables` (requires root). Next step: `rtnetlink` + nftables.

use std::net::Ipv4Addr;

use anyhow::{bail, Context, Result};
use serde::Serialize;
use tokio::process::Command;

pub const TAP_PREFIX: &str = "fc-tap";

#[derive(Debug, Clone, Serialize)]
pub struct TapConfig {
    pub index: u8,
    pub tap_name: String,
    pub host_ip: Ipv4Addr,
    pub guest_ip: Ipv4Addr,
    pub guest_mac: String,
}

impl TapConfig {
    pub fn for_index(index: u8) -> Self {
        Self {
            index,
            tap_name: format!("{TAP_PREFIX}{index}"),
            host_ip: Ipv4Addr::new(172, 16, index, 1),
            guest_ip: Ipv4Addr::new(172, 16, index, 2),
            guest_mac: format!("06:00:AC:10:{index:02X}:02"),
        }
    }
}

pub async fn create_tap(cfg: &TapConfig) -> Result<()> {
    let tap: &str = &cfg.tap_name;
    let addr = format!("{}/30", cfg.host_ip);
    let _ = delete_tap(tap).await;
    run("ip", &["tuntap", "add", "dev", tap, "mode", "tap"]).await?;
    run("ip", &["addr", "add", addr.as_str(), "dev", tap]).await?;
    run("ip", &["link", "set", "dev", tap, "up"]).await?;
    tracing::info!(tap = %cfg.tap_name, guest_ip = %cfg.guest_ip, "tap device ready");
    Ok(())
}

pub async fn delete_tap(name: &str) -> Result<()> {
    run("ip", &["link", "del", name]).await
}

/// One-time host setup: IP forwarding, NAT to the internet, and tenant isolation.
/// `protected_ports` are host TCP ports VMs must never reach (control plane, host agent).
/// Every rule is added only if it is not already present, so this is safe to run on each start.
pub async fn setup_host_networking(protected_ports: &[u16]) -> Result<()> {
    tokio::fs::write("/proc/sys/net/ipv4/ip_forward", "1")
        .await
        .context("enabling ip_forward (run the host agent as root)")?;

    let iface_owned = default_route_iface().await?;
    let iface: &str = &iface_owned;
    let taps_owned = format!("{TAP_PREFIX}+");
    let taps: &str = &taps_owned;

    ensure_rule("nat", "POSTROUTING", &["-o", iface, "-j", "MASQUERADE"], false).await?;
    // VMs must not talk to each other.
    ensure_rule("filter", "FORWARD", &["-i", taps, "-o", taps, "-j", "DROP"], true).await?;
    ensure_rule("filter", "FORWARD", &["-i", taps, "-o", iface, "-j", "ACCEPT"], false).await?;
    ensure_rule(
        "filter",
        "FORWARD",
        &[
            "-i", iface, "-o", taps, "-m", "conntrack", "--ctstate", "RELATED,ESTABLISHED",
            "-j", "ACCEPT",
        ],
        false,
    )
    .await?;
    for port in protected_ports {
        let port = port.to_string();
        ensure_rule(
            "filter",
            "INPUT",
            &["-i", taps, "-p", "tcp", "--dport", port.as_str(), "-j", "DROP"],
            true,
        )
        .await?;
    }
    tracing::info!(%iface, "host networking ready");
    Ok(())
}

/// Same as `ip -j route list default | jq -r '.[0].dev'` in your script.
pub async fn default_route_iface() -> Result<String> {
    let out = Command::new("ip")
        .args(["-j", "route", "list", "default"])
        .output()
        .await
        .context("running `ip route`")?;
    let routes: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    routes[0]["dev"]
        .as_str()
        .map(str::to_owned)
        .context("no default route found; is the host online?")
}

async fn ensure_rule(table: &str, chain: &str, rule: &[&str], insert_first: bool) -> Result<()> {
    let mut check = vec!["-t", table, "-C", chain];
    check.extend_from_slice(rule);
    if run("iptables", &check).await.is_ok() {
        return Ok(());
    }
    let mut add = vec!["-t", table, if insert_first { "-I" } else { "-A" }, chain];
    add.extend_from_slice(rule);
    run("iptables", &add).await
}

async fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .await
        .with_context(|| format!("running `{cmd}`"))?;
    if !out.status.success() {
        bail!(
            "`{cmd} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_matches_fcnet_setup_convention() {
        let cfg = TapConfig::for_index(0);
        assert_eq!(cfg.guest_mac, "06:00:AC:10:00:02");
        assert_eq!(cfg.guest_ip.to_string(), "172.16.0.2");

        let cfg = TapConfig::for_index(12);
        assert_eq!(cfg.tap_name, "fc-tap12");
        assert_eq!(cfg.guest_mac, "06:00:AC:10:0C:02");
        assert_eq!(cfg.host_ip.to_string(), "172.16.12.1");
    }

    #[test]
    fn every_index_gets_its_own_subnet_tap_and_mac() {
        let all: Vec<TapConfig> = (1..=254).map(TapConfig::for_index).collect();
        let unique = |f: fn(&TapConfig) -> String| {
            let mut v: Vec<String> = all.iter().map(f).collect();
            v.sort();
            v.dedup();
            v.len()
        };
        assert_eq!(unique(|c| c.tap_name.clone()), 254);
        assert_eq!(unique(|c| c.guest_ip.to_string()), 254);
        assert_eq!(unique(|c| c.guest_mac.clone()), 254);
        for c in &all {
            // Host and guest sit in the same /30 (x.x.i.0/30 holds .1 and .2).
            let (h, g) = (c.host_ip.octets(), c.guest_ip.octets());
            assert_eq!(h[..3], g[..3]);
            assert_eq!((h[3], g[3]), (1, 2));
            assert!(c.tap_name.len() <= 15, "Linux interface names are at most 15 bytes");
        }
        let last = TapConfig::for_index(254);
        assert_eq!(last.guest_mac, "06:00:AC:10:FE:02");
        assert_eq!(last.guest_ip.to_string(), "172.16.254.2");
    }
}
