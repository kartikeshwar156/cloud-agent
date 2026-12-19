#!/bin/bash
# Start script of a cloud-agent FerretDB VM (image ferretdb2, for MongoDB apps), installed as
# /usr/local/bin/ca-ferretdb by images/build-runtime.sh and run by ca-app.service.
#
#   app --MongoDB protocol, port 27017--> ferretdb --unix socket--> postgres + documentdb
#
# Env from the control plane: CA_DB_NAME, CA_DB_USER, CA_DB_PASSWORD.
# The data lives in Postgres on the VM's volume, mounted at /var/lib/ca-data. The user's
# password is set on every start: the control plane owns it.
# Creates /run/ca-ready once clients can log in; the host agent waits for it.
set -euo pipefail
: "${CA_DB_NAME:?}" "${CA_DB_USER:?}" "${CA_DB_PASSWORD:?}"

PG_MAJOR=__PG_MAJOR__
BIN=/usr/lib/postgresql/$PG_MAJOR/bin
DATA=/var/lib/ca-data/postgres
RUN=/var/run/postgresql

rm -f /run/ca-ready
if ! mountpoint -q /var/lib/ca-data; then
  echo "ca-ferretdb: /var/lib/ca-data is not mounted (the VM has no volume)" >&2
  exit 1
fi
install -d -o postgres -g postgres -m 2775 "$RUN"

if [ ! -s "$DATA/PG_VERSION" ]; then
  echo "ca-ferretdb: first boot: creating the database cluster on the volume"
  install -d -o postgres -g postgres -m 700 "$DATA"
  runuser -u postgres -- "$BIN/initdb" -D "$DATA" -E UTF8 --locale=C.UTF-8 --auth=peer >/dev/null
fi

# Postgres is not reachable from outside this VM: FerretDB checks the clients' passwords.
# pg_cron (used by documentdb) and FerretDB connect as the postgres user. documentdb runs a job
# every 2 seconds: pg_cron must not log each run, nor keep it in a table that never gets smaller.
printf 'local all all trust\nhost all all 127.0.0.1/32 trust\n' > /etc/ca-pg_hba.conf
chown postgres /etc/ca-pg_hba.conf

runuser -u postgres -- "$BIN/postgres" -D "$DATA" \
  -c listen_addresses=127.0.0.1 -c hba_file=/etc/ca-pg_hba.conf -c unix_socket_directories="$RUN" \
  -c shared_preload_libraries=pg_cron,pg_documentdb_core,pg_documentdb -c cron.database_name=postgres \
  -c cron.log_run=off -c cron.log_statement=off \
  -c max_connections=50 -c shared_buffers=128MB &
pg=$!
ferret=
# FerretDB first, then a fast shutdown of Postgres (SIGINT).
stop() {
  trap - TERM INT
  [ -n "$ferret" ] && kill -TERM "$ferret" 2>/dev/null && wait "$ferret" || true
  kill -INT "$pg" 2>/dev/null && wait "$pg" || true
}
trap stop TERM INT

for _ in $(seq 600); do
  runuser -u postgres -- "$BIN/pg_isready" -q -h "$RUN" && break
  if ! kill -0 "$pg" 2>/dev/null; then
    echo "ca-ferretdb: postgres exited while starting" >&2
    exit 1
  fi
  sleep 0.1
done

# MongoDB users are Postgres roles with documentdb's admin role.
runuser -u postgres -- psql -h "$RUN" -d postgres -v ON_ERROR_STOP=1 -q \
  -v usr="$CA_DB_USER" -v pw="$CA_DB_PASSWORD" <<'SQL'
SET client_min_messages = warning;
CREATE EXTENSION IF NOT EXISTS documentdb CASCADE;
SELECT format('CREATE ROLE %I LOGIN', :'usr')
 WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'usr') \gexec
ALTER ROLE :"usr" WITH LOGIN PASSWORD :'pw';
GRANT documentdb_admin_role TO :"usr";
SQL

install -d -o postgres -g postgres -m 755 /run/ferretdb
runuser -u postgres -- ferretdb --listen-addr=0.0.0.0:27017 --debug-addr=- --telemetry=disable \
  --state-dir=/run/ferretdb --log-level=warn \
  --postgresql-url="postgres://postgres@127.0.0.1:5432/postgres" &
ferret=$!

for _ in $(seq 300); do
  (exec 3<>/dev/tcp/127.0.0.1/27017) 2>/dev/null && break
  if ! kill -0 "$ferret" 2>/dev/null; then
    echo "ca-ferretdb: ferretdb exited while starting" >&2
    stop
    exit 1
  fi
  sleep 0.1
done

touch /run/ca-ready
echo "ca-ferretdb: ready: MongoDB protocol on port 27017, user $CA_DB_USER"
# If either of them ends, the script ends and systemd starts both again.
wait -n "$pg" "$ferret" || true
stop
exit 1
