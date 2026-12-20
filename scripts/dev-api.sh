#!/usr/bin/env bash
# Run the control plane (no root needed).
# Required: CA_DATABASE_URL, a Postgres database for the control plane's own state
#           (projects, deployments, jobs). Tables are created automatically on start.
#   one-time setup (as the postgres superuser):
#     sudo -u postgres psql -c "CREATE ROLE cloud_agent LOGIN PASSWORD 'devpassword';"
#     sudo -u postgres psql -c "CREATE DATABASE cloud_agent OWNER cloud_agent;"
#   then: CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent ./scripts/dev-api.sh
# Databases of deployed apps (Phase 2): each project gets its own Postgres / Valkey microVM
#           (images postgres18 / valkey9 / mysql84 / ferretdb2, see images/README.md). Passwords are stored encrypted
#           with the key in ~/.config/cloud-agent/secret.key (created on first start; or set
#           CA_SECRET_KEY / CA_SECRET_KEY_FILE). Keep that file: without it the passwords are lost.
# File storage: projects that use an S3 library get a bucket in one shared storage VM (image garage2).
#           CA_STORAGE_LIMIT_MIB (1024) and CA_STORAGE_VOLUME_MIB (20480) set its sizes.
# Optional: CA_SERVICES_MODE=shared plus
#           CA_POSTGRES_ADMIN_URL=postgres://postgres:PASSWORD@127.0.0.1:5432/postgres
#           (the old Phase 1 way: one database per app on a shared server, no VMs)
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${CA_DATABASE_URL:-}" ]]; then
  echo "CA_DATABASE_URL is not set; see the comment at the top of $0" >&2
  exit 1
fi
export RUST_LOG="${RUST_LOG:-info}"
exec cargo run -p api
