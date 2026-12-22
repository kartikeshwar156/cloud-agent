//! Host networking for microVMs, automated from `Notes/Scripts/FireCracker_API_Start.txt`.
//!
//! Each VM `i` (1..=254) gets its own /30:
//!   tap `fc-tap{i}`  host 172.16.i.1  guest 172.16.i.2  MAC 06:00:AC:10:{i:02X}:02
//! The Firecracker CI rootfs runs `fcnet-setup.sh`, which derives the guest IP from the MAC,
//! so the MAC and the tap IP have to match exactly like this.
//!
//! VMs can't reach each other, with one exception: a *link* lets one VM open TCP connections to
//! one port of another (an app to its own database). Links live in their own chain,
//! [`LINKS_CHAIN`]. VMs keep running while the host agent restarts, so the chain is never emptied:
//! [`sync_links`] compares it with the links that should be there.
//!
//! Shells out to `ip` and `iptables` (requires root). Next step: `rtnetlink` + nftables.

use std::net::Ipv4Addr;

use anyhow::{bail, Context, Result};
use serde::Serialize;
use tokio::process::Command;

pub const TAP_PREFIX: &str = "fc-tap";
/// iptables chain holding the VM-to-VM exceptions ([`allow_link`]).
pub const LINKS_CHAIN: &str = "CA-LINKS";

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
    run("ip", &["link", "del", name]).await.map(drop)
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
    // VMs must not talk to each other...
    ensure_rule("filter", "FORWARD", &["-i", taps, "-o", taps, "-j", "DROP"], true).await?;
    // ...except over a link. Each rule is inserted at the top, so the final order is: links,
    // replies on connections a link allowed, DROP.
    ensure_rule(
        "filter",
        "FORWARD",
        &["-i", taps, "-o", taps, "-m", "conntrack", "--ctstate", "RELATED,ESTABLISHED", "-j", "ACCEPT"],
        true,
    )
    .await?;
    let _ = run("iptables", &["-t", "filter", "-N", LINKS_CHAIN]).await; // fails if it exists
    ensure_rule("filter", "FORWARD", &["-i", taps, "-o", taps, "-j", LINKS_CHAIN], true).await?;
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

/// Lets the VM on tap `from` open TCP connections to port `port` of the VM on tap `to`.
/// Replies pass through the RELATED,ESTABLISHED rule.
pub async fn allow_link(from: &str, to: &str, port: u16) -> Result<()> {
    let rule = link_rule(from, to, port);
    let mut args = vec!["-t", "filter", "-A", LINKS_CHAIN];
    args.extend(rule.iter().map(String::as_str));
    run("iptables", &args).await?;
    tracing::info!(from, to, port, "link allowed");
    Ok(())
}

/// Removes a rule added by [`allow_link`]. Succeeds if it is gone afterwards.
pub async fn revoke_link(from: &str, to: &str, port: u16) -> Result<()> {
    let rule = link_rule(from, to, port);
    let mut args = vec!["-t", "filter", "-D", LINKS_CHAIN];
    args.extend(rule.iter().map(String::as_str));
    if run("iptables", &args).await.is_ok() {
        tracing::info!(from, to, port, "link revoked");
    }
    Ok(())
}

/// Makes [`LINKS_CHAIN`] hold exactly the links in `wanted` (from, to, port). Links that are there
/// already are not touched, so connections of running VMs are not interrupted.
pub async fn sync_links(wanted: &[Link]) -> Result<()> {
    let rules = run("iptables", &["-t", "filter", "-S", LINKS_CHAIN]).await?;
    let (stale, missing) = links_to_change(&rules, wanted);
    for (from, to, port) in &stale {
        revoke_link(from, to, *port).await?;
    }
    for (from, to, port) in &missing {
        allow_link(from, to, *port).await?;
    }
    tracing::info!(kept = wanted.len() - missing.len(), added = missing.len(), removed = stale.len(), "VM-to-VM links checked");
    Ok(())
}

/// (from tap, to tap, port)
pub type Link = (String, String, u16);

/// Compares the output of `iptables -S` with `wanted`: (rules to delete, links to add). A rule
/// that is there twice is deleted once.
fn links_to_change(rules: &str, wanted: &[Link]) -> (Vec<Link>, Vec<Link>) {
    let mut missing: Vec<Link> = wanted.to_vec();
    let mut stale = Vec::new();
    for present in rules.lines().filter_map(link_in) {
        match missing.iter().position(|w| *w == present) {
            Some(i) => drop(missing.swap_remove(i)),
            None => stale.push(present),
        }
    }
    (stale, missing)
}

/// `-A CA-LINKS -i fc-tap4 -o fc-tap2 -p tcp -m tcp --dport 5432 ...`
fn link_in(rule: &str) -> Option<Link> {
    let words: Vec<&str> = rule.split_whitespace().collect();
    let after = |flag: &str| words.iter().position(|w| *w == flag).and_then(|i| words.get(i + 1)).map(|w| w.to_string());
    Some((after("-i")?, after("-o")?, after("--dport")?.parse().ok()?))
}

/// The rule of a link: new TCP connections from one tap to one port behind another.
pub fn link_rule(from: &str, to: &str, port: u16) -> Vec<String> {
    [
        "-i", from, "-o", to, "-p", "tcp", "--dport", &port.to_string(), "-m", "conntrack", "--ctstate", "NEW",
        "-j", "ACCEPT",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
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
    run("iptables", &add).await.map(drop)
}

/// Returns what it printed.
async fn run(cmd: &str, args: &[&str]) -> Result<String> {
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
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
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
    fn a_link_allows_one_port_from_one_tap_to_another() {
        assert_eq!(
            link_rule("fc-tap4", "fc-tap2", 5432).join(" "),
            "-i fc-tap4 -o fc-tap2 -p tcp --dport 5432 -m conntrack --ctstate NEW -j ACCEPT"
        );
    }

    #[test]
    fn links_of_running_vms_stay_and_only_the_rest_changes() {
        let rules = "-N CA-LINKS\n\
            -A CA-LINKS -i fc-tap4 -o fc-tap2 -p tcp -m tcp --dport 5432 -m conntrack --ctstate NEW -j ACCEPT\n\
            -A CA-LINKS -i fc-tap4 -o fc-tap2 -p tcp -m tcp --dport 5432 -m conntrack --ctstate NEW -j ACCEPT\n\
            -A CA-LINKS -i fc-tap9 -o fc-tap2 -p tcp -m tcp --dport 5432 -m conntrack --ctstate NEW -j ACCEPT\n";
        let link = |from: &str, to: &str, port| (from.to_string(), to.to_string(), port);
        let wanted = [link("fc-tap4", "fc-tap2", 5432), link("fc-tap4", "fc-tap3", 6379)];
        let (stale, missing) = links_to_change(rules, &wanted);
        assert_eq!(stale, [link("fc-tap4", "fc-tap2", 5432), link("fc-tap9", "fc-tap2", 5432)], "the double and the old one");
        assert_eq!(missing, [link("fc-tap4", "fc-tap3", 6379)]);
        // What iptables prints for a rule of ours is read back as the same link.
        assert_eq!(link_in(&link_rule("fc-tap4", "fc-tap2", 5432).join(" ")), Some(link("fc-tap4", "fc-tap2", 5432)));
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
