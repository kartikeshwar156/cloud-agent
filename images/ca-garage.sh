#!/bin/bash
# Start script of the cloud-agent storage VM (image garage2), installed as
# /usr/local/bin/ca-garage by images/build-runtime.sh and run by ca-app.service.
#
# Garage serves the S3 API on port 3900 (app VMs reach it over a link) and its admin API on
# port 3903 (only the host can reach it: the control plane makes buckets and keys there).
#
# Env from the control plane: CA_STORAGE_ADMIN_TOKEN, CA_S3_REGION.
# Files and metadata live on the VM's volume, mounted at /var/lib/ca-data.
# Creates /run/ca-ready once Garage says it can read and write.
set -euo pipefail
: "${CA_STORAGE_ADMIN_TOKEN:?}" "${CA_S3_REGION:?}"

rm -f /run/ca-ready
if ! mountpoint -q /var/lib/ca-data; then
  echo "ca-garage: /var/lib/ca-data is not mounted (the VM has no volume)" >&2
  exit 1
fi
umask 077
DIR=/var/lib/ca-data/garage
install -d -m 700 "$DIR" "$DIR/meta" "$DIR/data"

# Only for talking to other Garage servers; there are none, but it is required.
if [[ ! -s "$DIR/rpc_secret" ]]; then
  od -An -tx1 -N32 /dev/urandom | tr -d ' \n' > "$DIR/rpc_secret.tmp"
  mv "$DIR/rpc_secret.tmp" "$DIR/rpc_secret"
fi

# SQLite and fsync: there is one copy of the data, so it must survive a power cut.
cat > /etc/garage.toml <<CONF
metadata_dir = "$DIR/meta"
data_dir = "$DIR/data"
db_engine = "sqlite"
metadata_fsync = true
data_fsync = true
metadata_auto_snapshot_interval = "6h"
replication_factor = 1
block_ram_buffer_max = "64MiB"

rpc_bind_addr = "127.0.0.1:3901"
rpc_public_addr = "127.0.0.1:3901"
rpc_secret_file = "$DIR/rpc_secret"

[s3_api]
api_bind_addr = "0.0.0.0:3900"
s3_region = "$CA_S3_REGION"

[admin]
api_bind_addr = "0.0.0.0:3903"
metrics_require_token = true
CONF

(
  for _ in $(seq 600); do
    if curl -fs -o /dev/null -m 2 http://127.0.0.1:3903/health; then
      touch /run/ca-ready
      echo "ca-garage: ready"
      exit 0
    fi
    sleep 0.1
  done
) &

export GARAGE_ADMIN_TOKEN="$CA_STORAGE_ADMIN_TOKEN"
# --single-node: on the first start, Garage sets itself up as a cluster of one.
exec garage server --single-node
