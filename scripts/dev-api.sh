#!/usr/bin/env bash
# Run the control plane (no root needed).
# Optional: CA_POSTGRES_ADMIN_URL=postgres://postgres:PASSWORD@127.0.0.1:5432/postgres
set -euo pipefail
cd "$(dirname "$0")/.."
export RUST_LOG="${RUST_LOG:-info}"
exec cargo run -p api
