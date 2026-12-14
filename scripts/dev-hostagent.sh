#!/usr/bin/env bash
# Build and run the host agent as root, pointed at the Firecracker files you already have.
# It adds iptables rules (NAT for VMs, VM-to-VM isolation) and creates fc-tapN devices.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FC_DIR="${FC_DIR:-$HOME/Desktop/FireCracker_Learning}"

cd "$ROOT"
cargo build -p hostagent

export CA_FIRECRACKER_BIN="${CA_FIRECRACKER_BIN:-$FC_DIR/firecracker}"
export CA_KERNEL="${CA_KERNEL:-$(ls "$FC_DIR"/vmlinux-* | sort -V | tail -1)}"
export CA_BASE_ROOTFS="${CA_BASE_ROOTFS:-$(ls "$FC_DIR"/*.ext4 | sort -V | tail -1)}"
export CA_WORK_DIR="${CA_WORK_DIR:-/var/lib/cloud-agent/vms}"
export RUST_LOG="${RUST_LOG:-info,firecracker=debug}"

GUEST_BIN="$ROOT/target/x86_64-unknown-linux-musl/release/ca-guest"
if [[ -z "${CA_GUEST_AGENT_BIN:-}" && -x "$GUEST_BIN" ]]; then
  export CA_GUEST_AGENT_BIN="$GUEST_BIN"
fi

echo "firecracker: $CA_FIRECRACKER_BIN"
echo "kernel:      $CA_KERNEL"
echo "base rootfs: $CA_BASE_ROOTFS (copied per VM, never modified)"
echo "guest agent: ${CA_GUEST_AGENT_BIN:-<not built, skipped>}"

exec sudo --preserve-env=CA_FIRECRACKER_BIN,CA_KERNEL,CA_BASE_ROOTFS,CA_WORK_DIR,CA_GUEST_AGENT_BIN,CA_HOSTAGENT_LISTEN,CA_GUEST_NAMESERVER,RUST_LOG \
  "$ROOT/target/debug/ca-hostagent"
