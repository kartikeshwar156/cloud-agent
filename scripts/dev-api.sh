#!/usr/bin/env bash
# Run the control plane (no root needed).
# Required: CA_DATABASE_URL, a Postgres database for the control plane's own state
#           (projects, deployments, jobs). Tables are created automatically on start.
#   one-time setup (as the postgres superuser):
#     sudo -u postgres psql -c "CREATE ROLE cloud_agent LOGIN PASSWORD 'devpassword';"
#     sudo -u postgres psql -c "CREATE DATABASE cloud_agent OWNER cloud_agent;"
#   then: CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent ./scripts/dev-api.sh
# Optional: CA_POSTGRES_ADMIN_URL=postgres://postgres:PASSWORD@127.0.0.1:5432/postgres
#           (lets deployed apps get their own Postgres database)
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${CA_DATABASE_URL:-}" ]]; then
  echo "CA_DATABASE_URL is not set; see the comment at the top of $0" >&2
  exit 1
fi
export RUST_LOG="${RUST_LOG:-info}"
exec cargo run -p api
