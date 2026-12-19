#!/bin/bash
# Start script of a cloud-agent MySQL database VM (image mysql84), installed as
# /usr/local/bin/ca-mysql by images/build-runtime.sh and run by ca-app.service.
#
# Env from the control plane: CA_DB_NAME, CA_DB_USER, CA_DB_PASSWORD.
# The data lives on the VM's volume, mounted at /var/lib/ca-data; the root disk is replaced on
# every boot. The user's password is set on every start: the control plane owns it.
# Creates /run/ca-ready once the database and user exist; the host agent waits for it.
set -euo pipefail
: "${CA_DB_NAME:?}" "${CA_DB_USER:?}" "${CA_DB_PASSWORD:?}"

DATA=/var/lib/ca-data/mysql
SOCK=/run/mysqld/mysqld.sock

rm -f /run/ca-ready
if ! mountpoint -q /var/lib/ca-data; then
  echo "ca-mysql: /var/lib/ca-data is not mounted (the VM has no volume)" >&2
  exit 1
fi
install -d -o mysql -g mysql -m 755 /run/mysqld

if [ ! -e "$DATA/.ca-initialized" ]; then
  echo "ca-mysql: first boot: creating the data directory on the volume"
  # Without the marker, an earlier attempt was cut off: nothing was stored in it yet.
  rm -rf "$DATA"
  install -d -o mysql -g mysql -m 750 "$DATA"
  # root can only log in from inside this VM (root@localhost, no password).
  mysqld --no-defaults --initialize-insecure --user=mysql --datadir="$DATA" --secure-file-priv=NULL
  sync
  touch "$DATA/.ca-initialized"
fi

# mysql_native_password: many client libraries need extra packages for the newer default.
# Sized for a small VM. The host firewall lets only the project's app VMs reach port 3306.
mysqld --no-defaults --user=mysql --datadir="$DATA" --socket="$SOCK" --pid-file=/run/mysqld/mysqld.pid \
  --bind-address=0.0.0.0 --port=3306 --mysqlx=OFF --skip-name-resolve \
  --character-set-server=utf8mb4 --mysql-native-password=ON \
  --innodb-buffer-pool-size=128M --innodb-redo-log-capacity=64M --performance-schema=OFF \
  --max-connections=50 --disable-log-bin --secure-file-priv=NULL &
pid=$!
trap 'kill -TERM $pid 2>/dev/null; wait $pid' TERM INT

for _ in $(seq 900); do
  mysqladmin --no-defaults --socket="$SOCK" -uroot ping >/dev/null 2>&1 && break
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "ca-mysql: mysqld exited while starting" >&2
    exit 1
  fi
  sleep 0.1
done

# The names are app_<project> (a-z, 0-9, _) and the password is hex, so they need no escaping.
mysql --no-defaults --socket="$SOCK" -uroot <<SQL
CREATE DATABASE IF NOT EXISTS \`$CA_DB_NAME\`;
CREATE USER IF NOT EXISTS '$CA_DB_USER'@'%' IDENTIFIED WITH mysql_native_password BY '$CA_DB_PASSWORD';
ALTER USER '$CA_DB_USER'@'%' IDENTIFIED WITH mysql_native_password BY '$CA_DB_PASSWORD';
GRANT ALL PRIVILEGES ON \`$CA_DB_NAME\`.* TO '$CA_DB_USER'@'%';
SQL

touch /run/ca-ready
echo "ca-mysql: ready: database $CA_DB_NAME, user $CA_DB_USER"
wait "$pid"
