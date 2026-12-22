# cloud-agent

A starting point for an "agent cloud" like ample.computer: an AI agent says "deploy this", and the
platform reads the repo, provisions the databases and services it needs, and boots it in a
Firecracker microVM. Written in Rust. See `Startup_Plan_Agent_Cloud.md` for the product plan.

```
 AI agent (Claude Code / Cursor / Codex)
        │  MCP (stdio)                       you, from a terminal
        ▼                                          │
   ca-mcp ───────────────┐                         ▼
                         ├──► ca-api  (control plane :8080) ◄── ca  (CLI)
                         │      │ analyzer → manifest
                         │      │ services → a database VM and a storage bucket per project, env vars
                         │      │ scheduler → pick host
                         │      ▼
                         │   ca-hostagent  (root, :7070, one per server)
                         │      │ network  → fc-tapN, 172.16.N.0/30, NAT, isolation
                         │      │ builder  → build VM: runtime image + /app, npm ci / pip install
                         │      │            then bake env + systemd units into the artifact
                         │      │ firecracker → API socket: machine-config, boot, drive, net, start
                         │      ▼
                         └─► microVM: systemd → ca-net, ca-app (your app), ca-guest (:9000)
                                ▲ health check: app port from the host (web) / ca-app stays up (worker)
                                │ link (iptables CA-LINKS: one port, app VM → its database VM only)
                             database microVM (durable): ca-postgres / ca-mysql / …, data on a volume
                             storage microVM (durable, one per host): ca-garage, a bucket per project
```

## What works and what is stubbed

| Piece | Crate | Status |
|---|---|---|
| Firecracker API client, boot, pause/resume, snapshot | `crates/firecracker` | working (not yet under `jailer`) |
| Tap devices, IP plan, NAT, VM-to-VM isolation | `crates/network` | working (shells out to `ip`/`iptables`) |
| Repo analyzer: runtime, image, build + start cmd, port, SQL/NoSQL/cache/storage/email/auth needs | `crates/analyzer` | working for Node and Python |
| Runtime images `python312`, `node22`, `postgres18` (+ pgvector), `valkey9` (base rootfs + packages, via chroot) | `images/build-runtime.sh` | working |
| Build VM (installs dependencies), then bake env + systemd units into the artifact | `crates/builder` | working |
| Host agent HTTP API (VMs, builds, readiness probes, volumes) | `crates/hostagent` | working |
| Durable VMs (saved spec, same IP, rebooted with backoff, clean stop, restored on start) and volumes | `crates/hostagent` | working |
| Links between VMs (one port from one VM to another) | `crates/network` | working |
| Control plane: projects, deploy history, build/runtime/deploy logs, stop | `crates/api` | working, state in Postgres |
| Background deploy jobs (`SKIP LOCKED` queue), crash recovery, reconcile with host agents | `crates/api` | working |
| Health checks (web: port answers; worker: stays up); old deployment serves until the new one is healthy | `crates/api` | working |
| A database VM per project: PostgreSQL 18 + pgvector, Valkey 9; passwords encrypted (AES-256-GCM); repaired by reconcile | `crates/api` (`dbvm.rs`, `secrets.rs`), `crates/services` | working (one host) |
| Shared Postgres per project (role + database), the Phase 1 way | `crates/services` | working with `CA_SERVICES_MODE=shared` |
| Backups (by hand; daily is off by default; restore), app volumes, resizing | `crates/hostagent`, `crates/api` | working |
| File storage: a private S3-compatible bucket per project (Garage), upload/download links, size limits | `crates/api` (`storage.rs`, `garage.rs`), `crates/services` | built; tested against a fake Garage, real checks in `phase_Tests/Phase_2_Round_3.md` |
| Email, app auth | `crates/services` | planned; stubs with a written plan |
| Platform OAuth 2.1 (needed for remote MCP connectors) | `crates/api/src/auth.rs` | shared bearer token for now |
| MCP server (stdio) | `crates/mcp` | working, 18 tools |
| CLI `ca` (`--format json`, exit codes 0 live / 1 failed / 2 needs input) | `crates/cli` | working |
| Guest agent `/health`, `/ready?check=tcp:PORT` | `guest` | working (TCP; vsock is the next step) |
| Scheduler | `crates/scheduler` | single host |
| Edge proxy / TLS / domains | `deploy/Caddyfile.example` | manual |
| Dashboard | `dashboard/` | not started |

## Quick start (on your machine)

### 1. Install Rust and build

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
cd ~/Desktop/cloud-agent
cargo build
cargo test
```

if build is failing because you are missing 'cc' i.e. C linked / compiler some rust dependencies need, then install them using 

```
sudo apt update
sudo apt install build-essential
```

These commands will install the 'build-essential' from ubuntu servers

The first build may show compile errors. This code was written without a compiler available,
so paste them to Claude and they will be fixed.

Add the musl target once. `scripts/dev-hostagent.sh` then builds the in-VM guest agent as a
static binary, and the host agent installs it in every VM (health checks of workers need it):

```bash
rustup target add x86_64-unknown-linux-musl
```

Build the runtime images once (a few minutes each, needs internet). Apps boot from them: Python
apps from `python312`, Node apps from `node22`:

```bash
sudo images/build-runtime.sh python312
sudo images/build-runtime.sh node22
```

### 2. Run the host agent (terminal 1, needs sudo)

```bash
./scripts/dev-hostagent.sh
```

It uses `~/Desktop/FireCracker_Learning/{firecracker, vmlinux-*, *.ext4}` (override with
`FC_DIR=...`). Your `ubuntu-24.04.ext4` is only ever copied, never changed. On start it enables IP
forwarding and adds iptables rules for NAT and for blocking VM-to-VM traffic, the same things your
manual script did.

Ctrl-C ends only the host agent. The VMs keep running, and the next host agent takes them over. To stop
all VMs use `ca stop-all --confirm` (data is kept; a project starts again with its next deploy).

To run without terminals, install both programs as systemd services: `./scripts/install-services.sh`.
They start with the machine, and updating them interrupts no app.

Test it on its own:

```bash
curl -s -X POST localhost:7070/vms -H 'content-type: application/json' -d '{"id":"test-1"}'
curl -s localhost:7070/vms
curl -s localhost:7070/vms/test-1/logs
ssh -i ~/Desktop/FireCracker_Learning/ubuntu-24.04.id_rsa root@172.16.1.2   # VM 1 -> 172.16.1.2
curl -s -X DELETE localhost:7070/vms/test-1
```

```
The commands then exercise the service on localhost:7070:

1) POST /vms starts a VM named test-1.
2) GET /vms lists running VMs.
3) GET /vms/test-1/logs retrieves that VM’s logs.
4) ssh ... root@172.16.1.2 connects from your host into the VM, using the specified private key.
5) DELETE /vms/test-1 stops and removes the VM.
```

### 3. Run the control plane (terminal 2)

The control plane keeps its own state (projects, deployment history, jobs) in Postgres. Create a
database for it once; tables are created automatically on start:

```bash
sudo apt install postgresql
sudo -u postgres psql -c "CREATE ROLE cloud_agent LOGIN PASSWORD 'devpassword';"
sudo -u postgres psql -c "CREATE DATABASE cloud_agent OWNER cloud_agent;"
export CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent
./scripts/dev-api.sh
```

### 4. Deploy the example app (terminal 3)

```bash
alias ca="$PWD/target/debug/ca"
ca analyze examples/python-fastapi-postgres   # python312, "python3 -m venv .venv && .venv/bin/pip install -r requirements.txt", uvicorn, port 8000
ca create api examples/python-fastapi-postgres
ca deploy api                        # queued -> building -> booting -> running (healthy), or failed + error_code
ca deployments api                   # deployment history
curl http://172.16.1.2:8000          # use the internal_url from the deploy output
ca logs api --kind build             # pip output; --kind runtime (VM console, default) or deploy (pipeline steps)
ca services api                      # its database VM api-postgres: address, state, env var names
ca stop api
ca delete api                        # also stops api-postgres; its data is kept unless --delete-data --confirm
```

Other examples: `examples/hello-python` (no dependencies, no build step),
`examples/node-express-pg` (`npm install`), `examples/python-worker` (`ca deploy NAME --kind worker`).
`ca --format json ...` prints one JSON document; the exit code says what happened (0 running,
1 failed, 2 the request needs more input).

The app's database runs in its own microVM (`api-postgres`, PostgreSQL 18 with pgvector), so build
the database images once first:

```bash
sudo images/build-runtime.sh postgres18
sudo images/build-runtime.sh valkey9          # for apps that use Redis (served by Valkey)
```

`ca services NAME add redis` adds a database the analyzer did not detect. The passwords are stored
encrypted with the key in `~/.config/cloud-agent/secret.key`: keep that file.

An app that uses an S3 library (`boto3`, `@aws-sdk/client-s3`, …) gets a private bucket for its files.
All buckets are in one storage VM, which needs its image once:

```bash
sudo images/build-runtime.sh garage2
ca create photos examples/python-photos && ca deploy photos
ca storage photos                    # bucket, limit, files, bytes used, env var names
ca storage photos add --limit 5G     # change the limit (1 GB by default)
```

`ca storage NAME add` gives a bucket to an app where none was detected. The upload and download links
work from this machine only, until there is an edge proxy (Phase 3). `ca backups` does not include the files in buckets.

The Phase 1 way, one database per app on a shared Postgres on the host, still works with
`CA_SERVICES_MODE=shared`:

```bash
sudo -u postgres psql -c "ALTER USER postgres PASSWORD 'devpassword';"
# postgresql.conf: listen_addresses = '*'
# pg_hba.conf:     host all all 172.16.0.0/16 scram-sha-256
sudo systemctl restart postgresql
CA_SERVICES_MODE=shared CA_POSTGRES_ADMIN_URL=postgres://postgres:devpassword@127.0.0.1:5432/postgres ./scripts/dev-api.sh
```

### 5. Let Claude Code deploy for you

```bash
claude mcp add cloud-agent -e CA_API_URL=http://127.0.0.1:8080 -- ~/Desktop/cloud-agent/target/debug/ca-mcp
```

Then, in Claude Code: *"deploy ~/Desktop/cloud-agent/examples/python-fastapi-postgres on cloud-agent"*.

## Code graph (Graphify)

`./scripts/setup-graphify.sh` installs [Graphify](https://github.com/Graphify-Labs/graphify),
registers its `/graphify` skill for Claude Code in this repo, builds an offline code-only graph in
`graphify-out/`, and adds git hooks that rebuild the graph on each commit. After that, ask the
graph instead of grepping, for example `graphify query "how does a deploy reach Firecracker?"`.

## Tests

```bash
cargo test                                   # unit + analyzer fixture tests
# control-plane tests need a Postgres role that may CREATE DATABASE:
CA_TEST_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent cargo test -p api
```

Manual checks per phase (real Firecracker, needs sudo) are in `phase_Tests/`.

## Environment variables

| Variable | Used by | Default |
|---|---|---|
| `CA_FIRECRACKER_BIN`, `CA_KERNEL`, `CA_BASE_ROOTFS` | host agent | required (set by the dev script) |
| `CA_WORK_DIR` | host agent | `/var/lib/cloud-agent/vms` |
| `CA_IMAGES_DIR` | host agent, `images/build-runtime.sh` | `/var/lib/cloud-agent/images` |
| `CA_ARTIFACTS_DIR` | host agent | `/var/lib/cloud-agent/artifacts` |
| `CA_VOLUMES_DIR` | host agent | `/var/lib/cloud-agent/volumes` (data of databases and app volumes) |
| `CA_BACKUP_DIR` | host agent | `/var/lib/cloud-agent/backups` (put it on another disk if you can) |
| `CA_STOP_GRACE_SECS` | host agent | `20` (time a durable VM gets to shut down cleanly) |
| `CA_GUEST_AGENT_BIN` | host agent | set by the dev script when the musl build exists |
| `CA_HOSTAGENT_LISTEN` | host agent | `127.0.0.1:7070` |
| `CA_GUEST_NAMESERVER` | host agent | `1.1.1.1` |
| `CA_API_LISTEN` | api | `127.0.0.1:8080` |
| `CA_DATABASE_URL` | api | required (control-plane state) |
| `CA_DEPLOY_WORKERS` | api | `4` |
| `CA_RECONCILE_SECS` | api | `30` |
| `CA_HEALTH_TIMEOUT_SECS` | api | `90` (a new VM must pass its health check within this) |
| `CA_WORKER_STABLE_SECS` | api | `10` (a worker must stay up this long) |
| `CA_BUILD_TIMEOUT_SECS` | api | `900` |
| `CA_SERVICES_MODE` | api | `vm` (a database VM per project); `shared` (Phase 1 shared Postgres) |
| `CA_SERVICE_TIMEOUT_SECS` | api | `120` (a database VM must be ready within this) |
| `CA_BACKUP_INTERVAL_SECS` | api | `0` (only by hand); e.g. `86400` backs up every volume once a day |
| `CA_MAX_APP_MEM_MIB`, `CA_MAX_APP_VCPUS` | api | `4096`, `4` (the most `ca deploy --memory / --cpus` may ask for) |
| `CA_BACKUP_KEEP_DAYS` | api | `7` (`0`: keep all; the newest backup of a live volume is always kept) |
| `CA_STORAGE_LIMIT_MIB` | api | `1024` (size limit of a new bucket) |
| `CA_STORAGE_VOLUME_MIB` | api | `20480` (disk of the storage VM, and the largest limit; can only grow) |
| `CA_STORAGE_PUBLIC_URL` | api | unset: the storage VM's address (where browsers reach it; used in links) |
| `CA_SECRET_KEY` / `CA_SECRET_KEY_FILE` | api | unset / `~/.config/cloud-agent/secret.key` (created, mode 600) |
| `CA_TEST_DATABASE_URL` | `cargo test -p api` | unset (control-plane tests print SKIPPED) |
| `CA_HOSTAGENT_URL` | api, cli | `http://127.0.0.1:7070` |
| `CA_API_TOKEN` | api, cli, mcp | unset (no auth) |
| `CA_POSTGRES_ADMIN_URL`, `CA_POSTGRES_PORT` | api | unset, `5432` |
| `CA_APPS_DOMAIN` | api | unset |
| `CA_API_URL` | cli, mcp | `http://127.0.0.1:8080` |
| `CA_FORMAT` | cli | `text` (`json`: one JSON document on stdout) |

## Roadmap

The phase plan is in `Notes/Phase_Based_Plan.md`; each finished phase has manual checks in
`phase_Tests/`.

- Phase 1 ✅ state in Postgres, background deploy jobs, crash recovery, reconcile.
- Phase 1.5 ✅ runtime images, build VMs, health checks, workers, structured errors and exit codes.
- Phase 2 (round 1) ✅ a database VM per project (PostgreSQL 18 + pgvector, Valkey 9), durable VMs,
  volumes, links, encrypted secrets, repair.
- Phase 2 (round 2) ✅ MySQL 8.4, FerretDB 2 (MongoDB apps), backups and restore, app volumes, resizing,
  memory and CPUs per app, out-of-memory messages.
- Phase 2 (round 3) ✅ blob storage (S3-compatible, Garage), a private
  bucket per project, upload and download links, size limits.
- Phase 2 (round 4), built, manual checks to be run: VMs that keep running when the host agent restarts,
  apps that start again after a reboot, systemd services, a kill switch (`ca stop-all`).
- Phase 2 (round 5), planned: several apps per project that call each other by a fixed name.
- Phases 3-8: real deploys (upload, zero downtime, domains), agent interface (OpenAPI, remote MCP),
  isolation (jailer, vsock), platform (accounts, cron), scale, business.
