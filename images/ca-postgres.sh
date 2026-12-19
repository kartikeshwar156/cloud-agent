#!/bin/bash
# Start script of a cloud-agent Postgres database VM (image postgres18), installed as
# /usr/local/bin/ca-postgres by images/build-runtime.sh and run by ca-app.service.
#
# Env from the control plane: CA_DB_NAME, CA_DB_USER, CA_DB_PASSWORD.
# The data lives on the VM's volume, mounted at /var/lib/ca-data; the root disk is replaced on
# every boot. The role's password is set on every start: the control plane owns it, so a
# rotated password (or a project created again on a kept volume) just works.
# Creates /run/ca-ready once the database and user exist; the host agent waits for it.
set -euo pipefail
: "${CA_DB_NAME:?}" "${CA_DB_USER:?}" "${CA_DB_PASSWORD:?}"

PG_MAJOR=__PG_MAJOR__
BIN=/usr/lib/postgresql/$PG_MAJOR/bin
DATA=/var/lib/ca-data/postgres
RUN=/var/run/postgresql

rm -f /run/ca-ready
if ! mountpoint -q /var/lib/ca-data; then
  echo "ca-postgres: /var/lib/ca-data is not mounted (the VM has no volume)" >&2
  exit 1
fi
install -d -o postgres -g postgres -m 2775 "$RUN"

if [ ! -s "$DATA/PG_VERSION" ]; then
  echo "ca-postgres: first boot: creating the database cluster on the volume"
  install -d -o postgres -g postgres -m 700 "$DATA"
  runuser -u postgres -- "$BIN/initdb" -D "$DATA" -E UTF8 --locale=C.UTF-8 \
    --auth-local=peer --auth-host=scram-sha-256 >/dev/null
fi

# Clients come from the project's app VMs: the host firewall lets only those reach port 5432.
printf 'local all postgres peer\nhost all all 172.16.0.0/16 scram-sha-256\n' > /etc/ca-pg_hba.conf
chown postgres /etc/ca-pg_hba.conf

runuser -u postgres -- "$BIN/postgres" -D "$DATA" \
  -c listen_addresses='*' -c hba_file=/etc/ca-pg_hba.conf -c unix_socket_directories="$RUN" \
  -c max_connections=50 -c shared_buffers=128MB &
pid=$!
# systemd stops the service with SIGTERM; a fast shutdown (SIGINT) does not wait for clients.
trap 'kill -INT $pid 2>/dev/null; wait $pid' TERM INT

for _ in $(seq 600); do
  runuser -u postgres -- "$BIN/pg_isready" -q -h "$RUN" && break
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "ca-postgres: postgres exited while starting" >&2
    exit 1
  fi
  sleep 0.1
done

# The role and database are created once; the password is applied every time.
runuser -u postgres -- psql -h "$RUN" -d postgres -v ON_ERROR_STOP=1 -q \
  -v db="$CA_DB_NAME" -v usr="$CA_DB_USER" -v pw="$CA_DB_PASSWORD" <<'SQL'
SELECT format('CREATE ROLE %I LOGIN', :'usr')
 WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'usr') \gexec
ALTER ROLE :"usr" WITH LOGIN PASSWORD :'pw';
SELECT format('CREATE DATABASE %I OWNER %I', :'db', :'usr')
 WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = :'db') \gexec
REVOKE ALL ON DATABASE :"db" FROM PUBLIC;
\connect :db
CREATE EXTENSION IF NOT EXISTS vector;
SQL

touch /run/ca-ready
echo "ca-postgres: ready: database $CA_DB_NAME, user $CA_DB_USER, pgvector enabled"
wait "$pid"
