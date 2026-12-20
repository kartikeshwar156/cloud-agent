# Images

The host agent boots every VM from a kernel (`CA_KERNEL`) and a root disk. The root disk is a copy
of one of these, made fresh on every boot:

- **The base rootfs** (`CA_BASE_ROOTFS`): Ubuntu 24.04 from the Firecracker CI, built with the steps
  in `Notes/Scripts/rootFsAndKernel.txt`. It is never modified.
- **Runtime images** in `/var/lib/cloud-agent/images/` (`CA_IMAGES_DIR`), built from the base
  rootfs by `build-runtime.sh` (run it once per image, as root, with internet):

| Image | What it has | Used for |
|---|---|---|
| `python312` | Python 3.12, pip, venv | Python apps (the analyzer's `image`) |
| `node22` | Node.js 22, npm | Node apps |
| `postgres18` | PostgreSQL 18 from the PGDG apt repository, pgvector, `/usr/local/bin/ca-postgres` | database VMs (Phase 2) |
| `mysql84` | MySQL 8.4 LTS from repo.mysql.com, `/usr/local/bin/ca-mysql` | MySQL VMs (Phase 2) |
| `ferretdb2` | FerretDB 2, PostgreSQL 17 and the DocumentDB extension, `/usr/local/bin/ca-ferretdb` | VMs for MongoDB apps (Phase 2) |
| `valkey9` | Valkey 9 built from source (the newest 9.x tag), `/usr/local/bin/ca-valkey` | Redis-compatible VMs (Phase 2) |
| `garage2` | Garage 2.6.0, the official binary, `/usr/local/bin/ca-garage` | the storage VM with every project's bucket (Phase 2, round 3) |

```bash
sudo images/build-runtime.sh python312
sudo images/build-runtime.sh node22
sudo images/build-runtime.sh postgres18
sudo images/build-runtime.sh valkey9
sudo images/build-runtime.sh mysql84
sudo images/build-runtime.sh ferretdb2
sudo images/build-runtime.sh garage2
/sbin/debugfs -R 'cat /etc/cloud-agent-runtime' /var/lib/cloud-agent/images/postgres18.ext4
```

The script copies the base rootfs, installs packages through `chroot`, blocks services from
starting during the install (`policy-rc.d`), and writes `/etc/cloud-agent-runtime` with the
versions. Rebuilding an image replaces it; running VMs keep their own copy until they reboot.

## Database VMs

`ca-postgres.sh`, `ca-valkey.sh`, `ca-mysql.sh` and `ca-ferretdb.sh` are the start scripts of the database images. The host agent
runs them as the VM's app (`ca-app.service`), with the credentials from the control plane in the
environment (`CA_DB_NAME`, `CA_DB_USER`, `CA_DB_PASSWORD`). The data is not on the root disk: it is
on the VM's **volume**, a separate ext4 file in `/var/lib/cloud-agent/volumes/` that is attached as
a second drive and mounted at `/var/lib/ca-data` (by its filesystem UUID, so the app waits for it).

- `ca-postgres`: on the first boot, `initdb` on the volume. On every start: allow password logins
  from the VM network, start Postgres, create the role and database if missing, set the password,
  `CREATE EXTENSION vector`, then create `/run/ca-ready`. The host agent calls the VM ready only
  when that file exists and the port answers.
- `ca-valkey`: writes its config (append-only file on the volume, `requirepass`, 256 MB memory
  limit, no eviction), starts `valkey-server`, and creates `/run/ca-ready` once it answers `PING`.
- `ca-mysql`: creates the data directory on the first boot, starts `mysqld`, then creates the
  database and user if missing and sets the password. `root` can only log in from inside the VM.
- `ca-ferretdb`: starts Postgres (only reachable inside the VM) with the DocumentDB extension, sets
  the user's password, then starts FerretDB on port 27017. The FerretDB and DocumentDB versions
  in `build-runtime.sh` belong together; change both (`FERRETDB_VERSION`, `DOCUMENTDB_VERSION`).

## Storage VM

`ca-garage.sh` is the start script of `garage2`. There is one such VM per host, `ca-storage`, for all
projects. It writes Garage's config, starts it as a single server with its files and metadata on the
volume, and creates `/run/ca-ready` once Garage says it is healthy. App VMs reach the S3 API (port
3900) over a link; the admin API (port 3903) is only for the control plane. The build prints the
binary's SHA-256; set `GARAGE_SHA256` to make the build refuse any other file, and `GARAGE_VERSION` to
choose another version. Garage is AGPL: we run it unmodified.

## Licenses

Real MongoDB and Redis are not offered as services, because of their licenses (SSPL, RSAL).
Valkey (BSD) replaces Redis; FerretDB on Postgres (Apache 2.0) replaces MongoDB.

## Later

1. **Smaller and faster.** Strip docs and locales, and share a read-only base disk with a small
   writable overlay per VM.
2. **Snapshots.** Boot each image once, snapshot it, and restore new VMs from the snapshot, so
   they start in milliseconds.
3. **OCI → ext4.** Turn OCI images into root disks, so Dockerfile-based apps can run.
