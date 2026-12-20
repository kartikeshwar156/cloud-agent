#!/usr/bin/env bash
# Build an image: the base rootfs plus a language runtime or a database, installed through chroot.
#
#   sudo images/build-runtime.sh python312  [BASE_ROOTFS]   apps: Python 3.12
#   sudo images/build-runtime.sh node22     [BASE_ROOTFS]   apps: Node 22
#   sudo images/build-runtime.sh postgres18 [BASE_ROOTFS]   database VMs: PostgreSQL 18 + pgvector
#   sudo images/build-runtime.sh valkey9    [BASE_ROOTFS]   database VMs: Valkey 9 (Redis-compatible)
#   sudo images/build-runtime.sh mysql84    [BASE_ROOTFS]   database VMs: MySQL 8.4 LTS
#   sudo images/build-runtime.sh ferretdb2  [BASE_ROOTFS]   database VMs: FerretDB 2 (MongoDB apps)
#   sudo images/build-runtime.sh garage2    [BASE_ROOTFS]   the storage VM: Garage 2 (S3-compatible)
#
# Output: $CA_IMAGES_DIR/<name>.ext4 (default /var/lib/cloud-agent/images), grown to $IMAGE_SIZE
# (default 4G; sparse, so it only uses the space it fills). The analyzer picks the runtime image
# from the project's language (python -> python312, node -> node22); the control plane picks the
# database image from the services a project needs (postgres -> postgres18, redis -> valkey9,
# mysql -> mysql84, mongo -> ferretdb2, object_storage -> garage2).
# Needs internet access on the host (apt, nodejs.org, apt.postgresql.org,
# repo.mysql.com, github.com, garagehq.deuxfleurs.fr). Takes a few minutes.
#
# Runtime images get build tools (gcc, make, pkg-config, libpq headers) so dependencies with
# native code (psycopg2, bcrypt, ...) can compile in the build VM. Database images get a start
# script (images/ca-<database>.sh) that keeps the data on the VM's volume
# (/var/lib/ca-data) and creates /run/ca-ready once it accepts clients.
set -euo pipefail

RUNTIME="${1:-}"
case "$RUNTIME" in
  python312 | node22 | postgres18 | valkey9 | mysql84 | ferretdb2 | garage2) ;;
  *)
    echo "usage: sudo $0 python312|node22|postgres18|valkey9|mysql84|ferretdb2|garage2 [BASE_ROOTFS]" >&2
    exit 2
    ;;
esac
if [[ $EUID -ne 0 ]]; then
  echo "run as root: sudo $0 $*" >&2
  exit 1
fi

# The base rootfs: argument, CA_BASE_ROOTFS, or the newest *.ext4 in the Firecracker folder of
# the user who ran sudo (same default as scripts/dev-hostagent.sh).
USER_HOME="$(getent passwd "${SUDO_USER:-root}" | cut -d: -f6)"
FC_DIR="${FC_DIR:-$USER_HOME/Desktop/FireCracker_Learning}"
BASE="${2:-${CA_BASE_ROOTFS:-$(ls "$FC_DIR"/*.ext4 2>/dev/null | sort -V | tail -1)}}"
if [[ -z "$BASE" || ! -f "$BASE" ]]; then
  echo "base rootfs not found; pass it as the second argument or set CA_BASE_ROOTFS" >&2
  exit 1
fi
OUT_DIR="${CA_IMAGES_DIR:-/var/lib/cloud-agent/images}"
SIZE="${IMAGE_SIZE:-4G}"
NODE_MAJOR="${NODE_MAJOR:-22}"
PG_MAJOR="${PG_MAJOR:-18}"
VALKEY_MAJOR="${VALKEY_MAJOR:-9}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

OUT="$OUT_DIR/$RUNTIME.ext4"
TMP="$OUT.tmp"
MNT="$(mktemp -d /tmp/ca-image-XXXXXX)"
DOWNLOADS="$(mktemp -d /tmp/ca-image-dl-XXXXXX)"

cleanup() {
  rm -f "$MNT/usr/sbin/policy-rc.d" 2>/dev/null || true
  for m in dev/pts dev proc sys; do
    mountpoint -q "$MNT/$m" && umount "$MNT/$m" || true
  done
  mountpoint -q "$MNT" && umount "$MNT" || true
  rmdir "$MNT" 2>/dev/null || true
  rm -rf "$DOWNLOADS"
  rm -f "$TMP"
}
trap cleanup EXIT

in_chroot() {
  chroot "$MNT" /usr/bin/env -i \
    PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8 \
    /bin/bash -euo pipefail -c "$1"
}

echo "==> $RUNTIME from $BASE ($SIZE) -> $OUT"
mkdir -p "$OUT_DIR"
cp --sparse=always "$BASE" "$TMP"
truncate -s "$SIZE" "$TMP"
e2fsck -fy "$TMP" >/dev/null || [[ $? -le 1 ]] # 1 = errors corrected
resize2fs "$TMP" >/dev/null

mount -o loop "$TMP" "$MNT"
mount -t proc proc "$MNT/proc"
mount -t sysfs sys "$MNT/sys"
mount --bind /dev "$MNT/dev"
mount --bind /dev/pts "$MNT/dev/pts"

# /tmp must be world-writable with the sticky bit: apt verifies signatures as the unprivileged
# `_apt` user, which needs a temp file there. Some base images (the Firecracker CI one) ship it
# as 0755, so `apt-get update` fails and apt falls back to stale package lists (404s). Fixing it
# in the image also fixes /tmp for every VM booted from it.
mkdir -p "$MNT/tmp" "$MNT/var/tmp"
chmod 1777 "$MNT/tmp" "$MNT/var/tmp"

# DNS for apt inside the chroot. ca-net.service rewrites resolv.conf when a VM boots.
rm -f "$MNT/etc/resolv.conf"
if [[ -s /run/systemd/resolve/resolv.conf ]]; then
  cp /run/systemd/resolve/resolv.conf "$MNT/etc/resolv.conf"
else
  cp -L /etc/resolv.conf "$MNT/etc/resolv.conf"
fi

# Packages must not start services inside the chroot (postgresql's postinst would try).
printf '#!/bin/sh\nexit 101\n' > "$MNT/usr/sbin/policy-rc.d"
chmod 755 "$MNT/usr/sbin/policy-rc.d"
APT_INSTALL="apt-get install -y -q --no-install-recommends -o Dpkg::Options::=--force-confold"

# The PostgreSQL project's apt repository (PGDG), for postgres18 and ferretdb2.
add_pgdg() {
  # No distro cluster: the start script creates one on the VM's volume at first boot.
  mkdir -p "$MNT/etc/postgresql-common"
  echo "create_main_cluster = false" > "$MNT/etc/postgresql-common/createcluster.conf"
  in_chroot "apt-get update -q --error-on=any && $APT_INSTALL ca-certificates curl"
  in_chroot 'install -d /usr/share/postgresql-common/pgdg \
    && curl -fsSL -o /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc https://www.postgresql.org/media/keys/ACCC4CF8.asc \
    && . /etc/os-release \
    && echo "deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt ${VERSION_CODENAME}-pgdg main" > /etc/apt/sources.list.d/pgdg.list'
}

COMMON="ca-certificates curl git build-essential pkg-config libpq-dev"
case "$RUNTIME" in
  python312)
    echo "==> apt: python3 (Ubuntu 24.04 ships 3.12), pip, headers, build tools"
    in_chroot "apt-get update -q --error-on=any && apt-get install -y -q --no-install-recommends \
      $COMMON python3 python3-pip python3-venv python3-dev \
      && apt-get clean && rm -rf /var/lib/apt/lists/*"
    VERSION="$(in_chroot 'python3 --version && pip3 --version | cut -d" " -f1-2')"
    [[ "$VERSION" == "Python 3.12"* ]] || echo "warning: expected Python 3.12, got: $VERSION" >&2
    ;;
  node22)
    echo "==> apt: build tools (for native npm modules)"
    in_chroot "apt-get update -q --error-on=any && apt-get install -y -q --no-install-recommends \
      $COMMON python3 xz-utils \
      && apt-get clean && rm -rf /var/lib/apt/lists/*"
    case "$(uname -m)" in
      x86_64) ARCH=x64 ;;
      aarch64) ARCH=arm64 ;;
      *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
    esac
    DIST="https://nodejs.org/dist/latest-v${NODE_MAJOR}.x"
    echo "==> node: latest v${NODE_MAJOR} from $DIST (checksum verified)"
    curl -fsSL "$DIST/SHASUMS256.txt" -o "$DOWNLOADS/SHASUMS256.txt"
    TARBALL="$(grep -oE "node-v${NODE_MAJOR}\.[0-9]+\.[0-9]+-linux-${ARCH}\.tar\.xz" "$DOWNLOADS/SHASUMS256.txt" | head -1)"
    [[ -n "$TARBALL" ]] || { echo "no linux-${ARCH} tarball listed in $DIST" >&2; exit 1; }
    curl -fsSL "$DIST/$TARBALL" -o "$DOWNLOADS/$TARBALL"
    (cd "$DOWNLOADS" && grep " $TARBALL\$" SHASUMS256.txt | sha256sum -c --quiet -)
    tar -xJf "$DOWNLOADS/$TARBALL" -C "$MNT/usr/local" --strip-components=1 \
      --exclude=CHANGELOG.md --exclude=README.md --exclude=LICENSE
    VERSION="$(in_chroot 'echo "node $(node --version), npm $(npm --version)"')"
    ;;
  postgres18)
    echo "==> apt: PostgreSQL ${PG_MAJOR} + pgvector from apt.postgresql.org (PGDG)"
    add_pgdg
    in_chroot "apt-get update -q --error-on=any && $APT_INSTALL postgresql-${PG_MAJOR} postgresql-${PG_MAJOR}-pgvector \
      && apt-get clean && rm -rf /var/lib/apt/lists/*"
    # ca-app.service runs ca-postgres; the distro's unit stays off.
    in_chroot "systemctl disable postgresql.service >/dev/null 2>&1 || true"
    sed "s/__PG_MAJOR__/${PG_MAJOR}/" "$SCRIPT_DIR/ca-postgres.sh" > "$MNT/usr/local/bin/ca-postgres"
    chmod 755 "$MNT/usr/local/bin/ca-postgres"
    VERSION="$(in_chroot "/usr/lib/postgresql/${PG_MAJOR}/bin/postgres --version; dpkg-query -W -f='pgvector \${Version}' postgresql-${PG_MAJOR}-pgvector" | tr '\n' ' ')"
    ;;
  valkey9)
    VALKEY_VERSION="${VALKEY_VERSION:-$(curl -fsSL "https://api.github.com/repos/valkey-io/valkey/tags?per_page=100" \
      | grep -oE "\"name\": *\"${VALKEY_MAJOR}\.[0-9]+\.[0-9]+\"" | grep -oE "${VALKEY_MAJOR}\.[0-9]+\.[0-9]+" | sort -V | tail -1)}"
    [[ -n "$VALKEY_VERSION" ]] || { echo "no valkey ${VALKEY_MAJOR}.x release found on github.com" >&2; exit 1; }
    echo "==> valkey ${VALKEY_VERSION}: built from source (github.com/valkey-io/valkey)"
    curl -fsSL "https://github.com/valkey-io/valkey/archive/refs/tags/${VALKEY_VERSION}.tar.gz" -o "$DOWNLOADS/valkey.tar.gz"
    mkdir -p "$MNT/tmp/valkey-src"
    tar -xzf "$DOWNLOADS/valkey.tar.gz" -C "$MNT/tmp/valkey-src" --strip-components=1
    in_chroot "apt-get update -q --error-on=any && $APT_INSTALL ca-certificates build-essential pkg-config"
    in_chroot 'make -C /tmp/valkey-src -j"$(nproc)" BUILD_TLS=no >/dev/null && make -C /tmp/valkey-src install PREFIX=/usr/local >/dev/null'
    # The compiler is only needed to build it.
    in_chroot "rm -rf /tmp/valkey-src && apt-get purge -y -q build-essential pkg-config >/dev/null \
      && apt-get autoremove -y -q >/dev/null && apt-get clean && rm -rf /var/lib/apt/lists/*"
    install -m 755 "$SCRIPT_DIR/ca-valkey.sh" "$MNT/usr/local/bin/ca-valkey"
    VERSION="$(in_chroot 'valkey-server --version | cut -d" " -f1-3')"
    ;;
  mysql84)
    echo "==> apt: MySQL 8.4 LTS from repo.mysql.com"
    in_chroot "apt-get update -q --error-on=any && $APT_INSTALL ca-certificates curl"
    in_chroot 'install -d /etc/apt/keyrings \
      && curl -fsSL -o /etc/apt/keyrings/mysql.asc https://repo.mysql.com/RPM-GPG-KEY-mysql-2025 \
      && . /etc/os-release \
      && echo "deb [signed-by=/etc/apt/keyrings/mysql.asc] https://repo.mysql.com/apt/ubuntu ${VERSION_CODENAME} mysql-8.4-lts" > /etc/apt/sources.list.d/mysql.list'
    # Only the server and client programs: the full server package would create a database on
    # this disk, but ca-mysql creates it on the VM's volume.
    in_chroot "apt-get update -q --error-on=any \
      && $APT_INSTALL mysql-community-server-core mysql-community-client-core mysql-community-client \
      && (id mysql >/dev/null 2>&1 || useradd --system --user-group --home-dir /nonexistent --shell /usr/sbin/nologin mysql) \
      && apt-get clean && rm -rf /var/lib/apt/lists/*"
    install -m 755 "$SCRIPT_DIR/ca-mysql.sh" "$MNT/usr/local/bin/ca-mysql"
    VERSION="$(in_chroot 'mysqld --version' | sed 's/.*Ver /MySQL /')"
    ;;
  ferretdb2)
    # These two must match: FerretDB's release notes name the documentdb version it needs.
    FERRETDB_VERSION="${FERRETDB_VERSION:-2.7.0}"
    DOCUMENTDB_VERSION="${DOCUMENTDB_VERSION:-0.107.0}"
    FERRETDB_PG=17
    [[ "$(uname -m)" == x86_64 ]] || { echo "ferretdb2 is only set up for x86_64" >&2; exit 1; }
    echo "==> PostgreSQL ${FERRETDB_PG} (PGDG) + documentdb ${DOCUMENTDB_VERSION} + FerretDB ${FERRETDB_VERSION} (github.com/FerretDB)"
    GH=https://github.com/FerretDB
    curl -fsSL -o "$DOWNLOADS/documentdb.deb" \
      "$GH/documentdb/releases/download/v${DOCUMENTDB_VERSION}-ferretdb-${FERRETDB_VERSION}/ubuntu24.04-postgresql-${FERRETDB_PG}-documentdb_${DOCUMENTDB_VERSION}.ferretdb.${FERRETDB_VERSION}_amd64.deb"
    curl -fsSL -o "$DOWNLOADS/ferretdb.deb" "$GH/FerretDB/releases/download/v${FERRETDB_VERSION}/ferretdb-amd64-linux.deb"
    add_pgdg
    mkdir -p "$MNT/tmp/ca-debs"
    cp "$DOWNLOADS"/*.deb "$MNT/tmp/ca-debs/"
    chmod -R a+rX "$MNT/tmp/ca-debs"
    in_chroot "apt-get update -q --error-on=any \
      && $APT_INSTALL postgresql-${FERRETDB_PG} /tmp/ca-debs/documentdb.deb /tmp/ca-debs/ferretdb.deb \
      && rm -rf /tmp/ca-debs && apt-get clean && rm -rf /var/lib/apt/lists/*"
    in_chroot "systemctl disable postgresql.service ferretdb.service >/dev/null 2>&1 || true"
    sed "s/__PG_MAJOR__/${FERRETDB_PG}/" "$SCRIPT_DIR/ca-ferretdb.sh" > "$MNT/usr/local/bin/ca-ferretdb"
    chmod 755 "$MNT/usr/local/bin/ca-ferretdb"
    VERSION="FerretDB ${FERRETDB_VERSION}, documentdb ${DOCUMENTDB_VERSION}, $(in_chroot "/usr/lib/postgresql/${FERRETDB_PG}/bin/postgres --version")"
    ;;
  garage2)
    # AGPL: we run the official binary unmodified.
    GARAGE_VERSION="${GARAGE_VERSION:-2.6.0}"
    case "$(uname -m)" in
      x86_64 | aarch64) ;;
      *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
    esac
    URL="https://garagehq.deuxfleurs.fr/_releases/v${GARAGE_VERSION}/$(uname -m)-unknown-linux-musl/garage"
    echo "==> Garage ${GARAGE_VERSION}: $URL"
    curl -fsSL "$URL" -o "$DOWNLOADS/garage"
    # The project publishes no checksum file; set GARAGE_SHA256 to insist on a known one.
    echo "    sha256 $(sha256sum "$DOWNLOADS/garage" | cut -d' ' -f1)"
    if [[ -n "${GARAGE_SHA256:-}" ]]; then
      echo "$GARAGE_SHA256  $DOWNLOADS/garage" | sha256sum -c --quiet -
    fi
    in_chroot "apt-get update -q --error-on=any && $APT_INSTALL ca-certificates curl \
      && apt-get clean && rm -rf /var/lib/apt/lists/*"
    install -m 755 "$DOWNLOADS/garage" "$MNT/usr/local/bin/garage"
    install -m 755 "$SCRIPT_DIR/ca-garage.sh" "$MNT/usr/local/bin/ca-garage"
    VERSION="$(in_chroot 'garage --version')"
    ;;
esac

echo "$RUNTIME: $VERSION (built $(date -u +%Y-%m-%dT%H:%M:%SZ) from $(basename "$BASE"))" \
  > "$MNT/etc/cloud-agent-runtime"
echo "==> installed: $VERSION"

rm -f "$MNT/usr/sbin/policy-rc.d"
for m in dev/pts dev proc sys; do umount "$MNT/$m"; done
umount "$MNT"
e2fsck -fy "$TMP" >/dev/null || [[ $? -le 1 ]]
mv "$TMP" "$OUT"
chmod 644 "$OUT"
echo "==> done: $OUT ($(du -h --apparent-size "$OUT" | cut -f1) apparent, $(du -h "$OUT" | cut -f1) on disk)"
echo "    restart the host agent if it is running; its log lists the installed images"
