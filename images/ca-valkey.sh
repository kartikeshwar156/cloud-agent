#!/bin/bash
# Start script of a cloud-agent Valkey database VM (image valkey9), installed as
# /usr/local/bin/ca-valkey by images/build-runtime.sh and run by ca-app.service.
#
# Env from the control plane: CA_DB_PASSWORD, optional CA_MAXMEMORY (default 256mb).
# The data (append-only file) lives on the VM's volume, mounted at /var/lib/ca-data.
# Creates /run/ca-ready once Valkey answers PING (not while it is still loading its data).
set -euo pipefail
: "${CA_DB_PASSWORD:?}"

rm -f /run/ca-ready
if ! mountpoint -q /var/lib/ca-data; then
  echo "ca-valkey: /var/lib/ca-data is not mounted (the VM has no volume)" >&2
  exit 1
fi
install -d -m 700 /var/lib/ca-data/valkey

umask 077
cat > /etc/ca-valkey.conf <<CONF
bind 0.0.0.0
port 6379
protected-mode no
dir /var/lib/ca-data/valkey
appendonly yes
appendfsync everysec
maxmemory ${CA_MAXMEMORY:-256mb}
maxmemory-policy noeviction
requirepass ${CA_DB_PASSWORD}
CONF

(
  for _ in $(seq 600); do
    if valkey-cli --no-auth-warning -a "$CA_DB_PASSWORD" ping 2>/dev/null | grep -q PONG; then
      touch /run/ca-ready
      echo "ca-valkey: ready"
      exit 0
    fi
    sleep 0.1
  done
) &

exec valkey-server /etc/ca-valkey.conf
