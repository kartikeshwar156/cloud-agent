#!/usr/bin/env bash
# Installs the host agent and the control plane as systemd services, so no terminal is needed and
# both start with the machine. Run it as your normal user; it asks for sudo.
#
#   ./scripts/install-services.sh              build, install and start (also to update)
#   ./scripts/install-services.sh --uninstall  stop and remove the services
#
# - VMs keep running during an update: the new host agent takes them over.
# - Settings are in /etc/cloud-agent/{hostagent,api}.env. They are written once, from the same
#   variables and defaults as the dev scripts, and never overwritten.
# - Uninstalling stops no VM and deletes no data. Run `ca stop-all --confirm` first to stop them.
# - Don't use the dev scripts at the same time: the ports are taken.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
LIB=/usr/local/lib/cloud-agent
ETC=/etc/cloud-agent
UNITS=/etc/systemd/system
SERVICES=(cloud-agent-hostagent.service cloud-agent-api.service)

if [[ $EUID -eq 0 ]]; then
  echo "run this as your normal user, not with sudo: the control plane runs as you" >&2
  exit 1
fi

if [[ "${1:-}" == "--uninstall" ]]; then
  sudo systemctl disable --now "${SERVICES[@]}" 2>/dev/null || true
  for s in "${SERVICES[@]}"; do sudo rm -f "$UNITS/$s"; done
  sudo rm -f "$LIB/ca-hostagent" "$LIB/ca-api" "$LIB/ca-guest"
  sudo systemctl daemon-reload
  echo "services removed. Kept: $ETC (settings), /var/lib/cloud-agent (data), and VMs that still run."
  exit 0
elif [[ $# -gt 0 ]]; then
  echo "usage: $0 [--uninstall]" >&2
  exit 2
fi

# The dev scripts' processes would hold the ports.
for s in hostagent:7070 api:8080; do
  port="${s#*:}" unit="cloud-agent-${s%:*}.service"
  if ! systemctl is-active --quiet "$unit" && ss -ltnH "sport = :$port" | grep -q .; then
    echo "port $port is in use. Close ${s%:*} in its terminal first (Ctrl-C; the VMs keep running)." >&2
    exit 1
  fi
done

cd "$ROOT"
cargo build --release -p hostagent -p api
cargo build --release -p guest --target x86_64-unknown-linux-musl

tmp="$(mktemp -d)"
trap 'rm -r "$tmp"' EXIT
FC_DIR="${FC_DIR:-$HOME/Desktop/FireCracker_Learning}"
cat > "$tmp/hostagent.env" <<ENV
CA_FIRECRACKER_BIN=${CA_FIRECRACKER_BIN:-$FC_DIR/firecracker}
CA_KERNEL=${CA_KERNEL:-$(ls "$FC_DIR"/vmlinux-* | sort -V | tail -1)}
CA_BASE_ROOTFS=${CA_BASE_ROOTFS:-$(ls "$FC_DIR"/*.ext4 | sort -V | tail -1)}
CA_GUEST_AGENT_BIN=$LIB/ca-guest
CA_WORK_DIR=${CA_WORK_DIR:-/var/lib/cloud-agent/vms}
CA_IMAGES_DIR=${CA_IMAGES_DIR:-/var/lib/cloud-agent/images}
CA_ARTIFACTS_DIR=${CA_ARTIFACTS_DIR:-/var/lib/cloud-agent/artifacts}
RUST_LOG=info
ENV
# Only if they are set now; the host agent has defaults for these.
env | grep -E '^CA_(VOLUMES_DIR|BACKUP_DIR|STOP_GRACE_SECS|HOSTAGENT_LISTEN|GUEST_NAMESERVER|BOOT_ARGS)=' >> "$tmp/hostagent.env" || true
if ! sudo test -e "$ETC/api.env"; then
  : "${CA_DATABASE_URL:?set it for the first install, as for dev-api.sh (it is saved in $ETC/api.env)}"
fi
{
  echo "RUST_LOG=info"
  # Whatever the control plane is configured with now.
  env | grep -E '^CA_' | grep -vE '^CA_(FIRECRACKER_BIN|KERNEL|BASE_ROOTFS|GUEST_AGENT_BIN|WORK_DIR|IMAGES_DIR|ARTIFACTS_DIR|VOLUMES_DIR|BACKUP_DIR|STOP_GRACE_SECS|HOSTAGENT_LISTEN|GUEST_NAMESERVER|BOOT_ARGS|ROOT|FORMAT)=' || true
} > "$tmp/api.env"

sudo install -d -m 755 "$LIB"
sudo install -d -m 700 "$ETC"
for f in hostagent.env api.env; do
  if sudo test -e "$ETC/$f"; then
    echo "kept $ETC/$f"
  else
    sudo install -m 600 "$tmp/$f" "$ETC/$f" # api.env holds a password; systemd reads it as root
    echo "wrote $ETC/$f"
  fi
done
# `install` replaces the file, so the binary of a running service can be updated.
sudo install -m 755 target/release/ca-hostagent target/release/ca-api "$LIB/"
sudo install -m 755 target/x86_64-unknown-linux-musl/release/ca-guest "$LIB/"
for s in "${SERVICES[@]}"; do
  sed "s/@USER@/$USER/" "deploy/$s" > "$tmp/$s"
  sudo install -m 644 "$tmp/$s" "$UNITS/$s"
done
sudo systemctl daemon-reload
sudo systemctl enable "${SERVICES[@]}"
sudo systemctl restart "${SERVICES[@]}"
echo
echo "running. Logs: journalctl -fu cloud-agent-hostagent   journalctl -fu cloud-agent-api"
