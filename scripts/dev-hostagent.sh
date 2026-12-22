#!/usr/bin/env bash
# Build and run the host agent as root, pointed at the Firecracker files you already have.
# It adds iptables rules (NAT for VMs, VM-to-VM isolation) and creates fc-tapN devices.
#
# Also builds the guest agent (static, musl) that runs inside every VM: health checks of
# workers and the "listening on 127.0.0.1 only" hint need it. One-time setup:
#   rustup target add x86_64-unknown-linux-musl
# Runtime images are built separately, once:
#   sudo images/build-runtime.sh python312 && sudo images/build-runtime.sh node22
#   sudo images/build-runtime.sh postgres18 && sudo images/build-runtime.sh valkey9   (databases)
#   sudo images/build-runtime.sh mysql84 && sudo images/build-runtime.sh ferretdb2    (databases)
# Database VMs keep their data on volumes in /var/lib/cloud-agent/volumes (CA_VOLUMES_DIR) and
# are booted again when they stop. Every VM is saved in /var/lib/cloud-agent/specs.
# Ctrl-C ends only the host agent: the VMs keep running and the next one takes them over.
# `ca stop-all --confirm` stops them. Without terminals: scripts/install-services.sh.
# Backups of the volumes go to /var/lib/cloud-agent/backups (CA_BACKUP_DIR).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FC_DIR="${FC_DIR:-$HOME/Desktop/FireCracker_Learning}"

cd "$ROOT"
cargo build -p hostagent

GUEST_BIN="$ROOT/target/x86_64-unknown-linux-musl/release/ca-guest"
if rustup target list --installed 2>/dev/null | grep -q x86_64-unknown-linux-musl; then
  cargo build --release -p guest --target x86_64-unknown-linux-musl
else
  echo "warning: musl target missing, guest agent not rebuilt (rustup target add x86_64-unknown-linux-musl)" >&2
fi

export CA_FIRECRACKER_BIN="${CA_FIRECRACKER_BIN:-$FC_DIR/firecracker}"
export CA_KERNEL="${CA_KERNEL:-$(ls "$FC_DIR"/vmlinux-* | sort -V | tail -1)}"
export CA_BASE_ROOTFS="${CA_BASE_ROOTFS:-$(ls "$FC_DIR"/*.ext4 | sort -V | tail -1)}"
export CA_WORK_DIR="${CA_WORK_DIR:-/var/lib/cloud-agent/vms}"
export CA_IMAGES_DIR="${CA_IMAGES_DIR:-/var/lib/cloud-agent/images}"
export CA_ARTIFACTS_DIR="${CA_ARTIFACTS_DIR:-/var/lib/cloud-agent/artifacts}"
export RUST_LOG="${RUST_LOG:-info,firecracker=debug}"

if [[ -z "${CA_GUEST_AGENT_BIN:-}" && -x "$GUEST_BIN" ]]; then
  export CA_GUEST_AGENT_BIN="$GUEST_BIN"
fi

echo "firecracker: $CA_FIRECRACKER_BIN"
echo "kernel:      $CA_KERNEL"
echo "base rootfs: $CA_BASE_ROOTFS (copied per VM, never modified)"
echo "images:      $CA_IMAGES_DIR ($(ls "$CA_IMAGES_DIR" 2>/dev/null | grep '\.ext4$' | tr '\n' ' ' || true))"
echo "artifacts:   $CA_ARTIFACTS_DIR"
echo "guest agent: ${CA_GUEST_AGENT_BIN:-<not built, skipped: workers cannot pass their health check>}"

exec sudo --preserve-env=CA_FIRECRACKER_BIN,CA_KERNEL,CA_BASE_ROOTFS,CA_WORK_DIR,CA_IMAGES_DIR,CA_ARTIFACTS_DIR,CA_VOLUMES_DIR,CA_BACKUP_DIR,CA_STOP_GRACE_SECS,CA_GUEST_AGENT_BIN,CA_HOSTAGENT_LISTEN,CA_GUEST_NAMESERVER,RUST_LOG \
  "$ROOT/target/debug/ca-hostagent"
