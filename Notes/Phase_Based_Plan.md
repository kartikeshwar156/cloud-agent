# cloud-agent: phase-based plan

*Updated 2026-12-19: blob storage moved from Phase 6 to Phase 2, round 3. The plan covers every
feature on ample.computer's comparison page and its
`AGENTS.md`, mapped onto the current code.*

## Decisions

1. **Build on Phase 1, don't rewrite.** Phase 1 compiles, 23 tests pass, and it was run end to
   end with the real binaries. Later phases reuse its job queue (`api/src/jobs.rs`), reconciler
   (`api/src/reconcile.rs`) and database layer (`api/src/db.rs`).
2. **Every project gets its own database VMs:** one per kind the code needs. App VMs are
   disposable; database VMs and their data volumes live on. The shared Postgres stays as
   `services.mode = shared` for development, the free tier and as a fallback.
3. **Licences:** use Valkey (not Redis) and FerretDB, marketed as "MongoDB-compatible" (not
   MongoDB). Redis and MongoDB themselves can't be offered as a service without a licence.
4. **Same delivery for every phase:**
   - its own branch;
   - `cargo build`, all tests and clippy clean;
   - `graphify update .`;
   - a `phase_Tests/<Phase>.md` with manual checks and a pass/fail table;
   - a check-in before the next phase.

## What each feature needs

| Mark | Meaning |
|---|---|
| 🟢 | Claude builds it and verifies it fully on this machine |
| 🔵 | Claude builds it and tests it against the fake host agent; **you** verify it with sudo on real Firecracker |
| 🟠 | Claude builds it and verifies it locally; going live needs **your** accounts, domain or servers (named in the item) |
| 🟣 | Only partly possible: the mechanism plus a first set, then ongoing work |

---

## Feature parity with Ample

| Ample feature | Phase | Mark |
|---|---|---|
| Each app is a long-running process in its own microVM with its own kernel | 1 ✅ | — |
| Build from source, no Docker image needed | 1.5 | 🔵 |
| Separate build and runtime logs | 1.5 | 🔵 |
| Background workers (`--kind worker`) | 1.5 | 🔵 |
| Synchronous deploy, JSON output, exit codes 0 live / 1 failed / 2 needs input | 1.5 | 🟢 |
| Postgres + pgvector, MySQL, Redis, MongoDB, each in its own microVM, automatic | 2 | 🔵 |
| Persistent volumes attached to the app | 2 | 🔵 |
| Database backups and restore *(ours; not on Ample's page)*: by hand in the first release, automatic ones premium later | 2 | 🔵 |
| Memory and CPUs per app, clear out-of-memory errors *(ours)* | 2 | 🔵 |
| Deploy by tar.gz upload; secret files never uploaded | 3 | 🟢 |
| Unchanged redeploy is a no-op (`unchanged: true`); `execution_key` makes retries safe | 3 | 🟢 |
| Editable plan file + `up` deploys in dependency order | 3 | 🟢 |
| Encrypted environment variables | 3 | 🟢 |
| Zero-downtime deploys + rollback *(ours)* | 3 | 🔵 |
| HTTPS URL per app; custom domains with automatic TLS | 3 | 🟠 public IP, domain, DNS |
| WebSockets, streaming, requests of 10+ minutes | 3 | 🟢 (proxy config) |
| CLI, REST API, OpenAPI 3.1 spec | 4 | 🟢 |
| Remote MCP server (Streamable HTTP); every CLI command is a tool | 4 | 🟢 |
| A2A endpoint, agent card, agent skills, `llms.txt`, MCP server card | 4 | 🟢 |
| Isolation: jailer, cgroups, seccomp, vsock *(ours; needed before outside users)* | 5 | 🔵 |
| Accounts, workspaces, scoped tokens, OAuth (client credentials, 15-minute tokens) | 6 | 🟢 |
| Agent signup without a person; claim by email within 48 h | 6 | 🟢 (🟠 real email from Phase 8) |
| Scheduled jobs: cron or interval, time zone, command or HTTP request, retries, history | 6 | 🟢 HTTP / 🔵 command |
| Raw machines: `server create --template`, `server exec`, `service start` | 6 | 🔵 |
| S3-compatible storage buckets + upload URLs | 2, round 3 | 🔵 (Garage, self-hosted) |
| Languages: Go, Ruby, PHP, Java, .NET, Elixir, Rust (besides Node, Python, static) | 6 | 🔵 |
| Catalogue of verified framework recipes (Ample has 2,144) | 6 | 🟣 mechanism + ~20 recipes |
| Idle sleep, wake on request, `awake` wrapper | 7 | 🔵 |
| Regions (USA / Europe), placed automatically; multiple hosts | 7 | 🟠 servers in two regions |
| CDN for static files and buckets | 7 | 🟠 Cloudflare/Bunny, or our caching proxy |
| Transactional email: verified sender, MJML/HTML templates | 8 | 🟠 SES/Postmark/Resend + DNS |
| Plans (free 2 apps / Pro 10 / Scale 50), usage metering, spending cap on by default | 8 | 🟢 logic / 🟠 Stripe for payments |
| Abuse controls (spam, mining, phishing) | 8 | 🟣 |
| Not offered by Ample: GPUs, Kubernetes | — | out of scope |

---

## Code today, and the changes many features depend on

| Area | Today | Needed by |
|---|---|---|
| `crates/firecracker` `VmSpec` | One drive (rootfs), one NIC, no vsock | volumes (2A), vsock (5), snapshots (7) |
| `crates/hostagent` `state.rs` | VMs only in memory; destroy deletes the work dir; Ctrl-C kills everything | durable VMs (2A), builds (1.5), sleep (7) |
| `crates/builder` | Copies the base rootfs, writes `/app`, env, systemd units; no install step | build VMs (1.5), runtime images (1.5, 6) |
| `guest/` | `GET /health` over TCP :9000 | readiness checks (1.5, 2), exec (5, 6), logs |
| `crates/network` | One /30 per VM index; VM-to-VM traffic dropped | app→database rules (2B), fixed slots (2A) |
| `crates/api` | Jobs: `deploy`; deployments, service status | jobs `build`, `provision_service`, `cron_run`, `backup`, `wake` |
| `crates/analyzer` | runtime, start command, port, services | build/install commands, `kind`, plan file, recipes |

Five design changes come early, because later phases build on them.

### D1. Workload kinds
- Every VM and deployment has a `kind`:
  - `web` (has a port, gets a URL);
  - `worker` (no port);
  - `service` (database);
  - `server` (raw machine).
- `proto::CreateVmRequest.kind` and `deployments.kind` (migration `0002`). `web` and `worker`
  exist since 1.5; `service` comes with Phase 2, `server` with Phase 6.
- Health check, routing, restart policy and billing all depend on the kind.

### D2. Guest agent v2
One small static binary, extended phase by phase:

| Feature | Phase |
|---|---|
| `/health` with `app_active` | today |
| `/ready?check=tcp:PORT`, `app_restarts` in `/health` | 1.5 ✅ |
| `/ready?check=pg` (and the other engines) | 2 |
| `/exec` (runs a command, streams output) | 5, over vsock only |
| `/logs` | 5 |

**Rule:** `/exec` never listens on TCP. It waits for vsock, so an app inside the VM can't be
reached through it from the network.

### D3. Host agent v2
- `VmSpec` gains `extra_drives: Vec<DriveSpec>` and `vsock: Option<VsockSpec>`.
- The host agent saves each VM's spec in `CA_WORK_DIR/specs/<id>.json`, and on start boots
  `restart = always` VMs again.
- New APIs:
  - `POST /builds` (1.5)
  - `POST/DELETE /volumes` (2A)
  - `POST /vms/{id}/exec` (5)
  - `POST /vms/{id}/sleep|wake` (7)

### D4. Secrets store (Phase 2C)
- `api/src/secrets.rs`: AES-256-GCM with `CA_SECRET_KEY`, and a `secrets` table.
- Used for database credentials (2), environment variables (3), job tokens (6) and OAuth client
  secrets (6).
- Values are never returned by any API, only the names.

### D5. Workspaces from the start
- Migration `0002` adds `workspace text NOT NULL DEFAULT 'default'` to `projects`, `jobs` and
  every new table (done in 1.5).
- Phase 6 then only has to filter by the caller's workspace, with no data migration.

---

## Phase 1: Foundations ✅

Done and committed on branch `phase-1-foundations`; all manual checks in
`phase_Tests/Phase_1_Foundations.md` passed.

- Postgres state (`CA_DATABASE_URL`).
- Deploys as jobs in a Postgres queue (`SKIP LOCKED`, one running job per project), with crash
  recovery.
- Reconcile with the host agents on start and every 30 s.
- 23 tests (there were 6).

---

## Phase 1.5: Build and run real apps ✅

Done on branch `phase-1.5-build-and-health` (2026-12-15). Checks are in
`phase_Tests/Phase_1.5_Build_and_Health.md`; the user ran them all on real Firecracker VMs
(2026-12-18) and they passed, except optional check 6 (shared Postgres), skipped because Phase 2
tests app-to-database with database VMs. Two bugs found in those runs were fixed: VMs had no
default route (network unit ran before the IP was set), and pip could not upgrade apt-installed
packages (Python apps now use `/app/.venv`). Automated: 38 tests (12 control-plane, 12 analyzer
fixture + unit, 9 builder/host agent/guest units, 5 others), clippy clean, plus an end-to-end run of the real
`ca-api`, `ca` and `ca-mcp` against a fake host agent.

Real apps install their dependencies and are reported healthy only when they actually answer.

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Runtime images** `node22.ext4`, `python312.ext4` (from the Ubuntu base, packages installed through chroot) | 🔵 | `images/build-runtime.sh`; host agent `CA_IMAGES_DIR`; analyzer picks the image from `runtime` |
| 2 | **Build VM:** boots the runtime image with the app, runs `npm ci && npm run build` or `pip install -r requirements.txt` (`ca-build.service`), then powers off. Its disk becomes the build artifact `artifacts/<build>.ext4` | 🔵 | `builder::build()`; host agent `POST /builds` (waits for exit, reads the exit code from the image); `firecracker` waits for the process to exit |
| 3 | **Deploy from the artifact:** copy the artifact (not the base image); bake writes only env and units | 🔵 | `BakeSpec.base_rootfs` = artifact; new deployment status `building` |
| 4 | **Build logs** kept per deployment; runtime logs = console + `ca-app` journal | 🔵 | table `deployment_logs(deployment, kind, at, line)`; `GET …/logs?kind=build\|runtime` |
| 5 | **Health check:** `running` only when the guest `/health` answers **and** the app port accepts connections, within 90 s. Otherwise `failed`, with the last 50 log lines | 🔵 | `api/src/deploy.rs` readiness loop; guest `/ready?check=tcp:PORT` |
| 6 | **Workers** (`kind = worker`): no port, healthy = `ca-app` active for 10 s | 🔵 | D1 |
| 7 | **CLI/MCP:** `--format json`; exit codes 0 live / 1 failed / 2 needs input (e.g. no start command); errors carry `code` + `hint` | 🟢 | `cli/src/main.rs`; `AppError` gets a `code` |

**Tests:**
- The fake host agent learns `/builds` (success, failure, slow), readiness and workers.
- Analyzer fixtures get `build_command`.
- Manual: FastAPI + `psycopg2` and Express + `pg` deploy and answer; a bad start command ends
  `failed` with a log excerpt; a worker runs.

**Done when:** those manual checks pass, and a build failure shows the pip or npm error in
`ca logs --kind build`.

**As built (differences from the table above):**
- **The health check runs from the host,** through a new host agent route
  `GET /vms/{id}/ready`. Web apps: the host connects to `guest_ip:port`, which is what a user
  reaches. That also catches apps that listen on 127.0.0.1 only: the probe then asks the guest's
  `/ready?check=tcp:PORT` and says "bind it to 0.0.0.0". It works without the guest agent. Workers:
  the guest agent's `app_active` and `app_restarts` (systemd `NRestarts`); a restart resets the
  10 s window.
- **The previous deployment keeps serving until the new one is healthy** (build, boot and health
  check happen first; then the switch; then the old VM stops). A failed build or health check
  leaves the app as it was. This is Phase 3 item 4 without the proxy switch: until the edge
  proxy exists, the new VM still has a new IP.
- **Builds:** `POST /builds` runs in a spawned task and a second request for the same id joins it,
  so a control plane that crashes mid-build resumes cleanly. Booting an artifact *moves* it into
  the VM's directory (no copy); Phase 3's rollback will keep artifacts instead.
- **Logs:** table `deployment_logs` with kinds `build`, `runtime` (the console tail kept when a
  health check fails) and `deploy` (pipeline steps). `GET …/logs?kind=…&deployment=…&lines=…`.
- **Errors:** every API error is `{error, code, hint}`; failed deployments carry `error_code`
  (`build_failed`, `health_check_failed`, `boot_failed`, `image_missing`, `no_capacity`,
  `vm_lost`, `no_start_command`, `deploy_failed`). Phase 4 item 3 adds `stage`, `log_tail` and
  pattern hints on top.
- **Migration `0002`** also did D5 (`workspace` on `projects`, `jobs`, `deployment_logs`) and the
  `web`/`worker` part of D1 (`deployments.kind`).
- Build VMs get 2 vCPUs and 2 GiB; Python dependencies install system-wide
  (`PIP_BREAK_SYSTEM_PACKAGES`), since each VM runs one app.

---

## Phase 2: A database per app, each in its own microVM

**Round 1 built** on branch `phase-2-databases` (2026-12-18): 2A, 2B, 2C, 2D and the interface.
Checks with tick boxes are in `phase_Tests/Phase_2_Databases.md` (to be run by the user on real
Firecracker). **Round 2 built** on branch `phase-2-round-2` (2026-12-19): 2A+, 2E, 2F, 2G
and resizing. Added on the user's request: memory and CPUs per app, out-of-memory messages, and
automatic backups off by default. Checks: `phase_Tests/Phase_2_Round_2.md`. **Round 3 is next:**
blob storage (2H, below). Different from the plan below:

- 2G copies the whole volume while the VM is paused, instead of nightly dumps: one method for every
  engine and for app volumes, no dump tools or `/exec` needed. Backups are on the same host; sending
  them elsewhere is still to do.
- 2A+ is added with `ca volume NAME add /data`; `volumes = […]` in a plan file comes with Phase 3.
  An app with a volume has a short downtime per deploy (one disk, one VM).
- Automatic backups are built but **off by default** (`CA_BACKUP_INTERVAL_SECS=0`): not core for the
  first release, planned as a premium feature (Phase 8). Backups by hand work.
- App volumes stay as an optional extra, for apps that need a real disk (SQLite, existing software
  that writes to a folder). The main place for uploads will be blob storage (round 3).
- The images are targets of `images/build-runtime.sh`, not scripts of their own.

Round 1's differences from the plan below:

- Newer engines: **PostgreSQL 18** (PGDG apt repository; Ubuntu 24.04 only has 16) and
  **Valkey 9** (built from the newest 9.x tag), images `postgres18` / `valkey9`, start scripts
  `images/ca-postgres.sh` / `ca-valkey.sh`.
- Readiness: the start script creates `/run/ca-ready` and the guest agent checks
  `/ready?check=file:/run/ca-ready` (plus the port from the host), instead of a `pg` check.
- `pg_hba` admits the whole VM network with a password; the firewall link (2B) is what keeps
  other projects out. The credentials come in as the VM's env, not `/etc/ca/service.env`.
- Valkey uses `requirepass` (one user), not ACL users yet.
- Provisioning runs inside the deploy job (and `POST …/services`), not a separate
  `provision_service` job; `CA_SERVICES_MODE=vm|shared` picks VMs or the Phase 1 shared Postgres.
- The analyzer detects the `pgvector` package; `langchain` and Prisma `vector` are not detected yet.
- `ca delete NAME [--delete-data --confirm]` and `ca services NAME remove KIND [--delete-data
  --confirm]`: the data (volume and password) is kept unless asked. Restore and resize come with 2G.

```
 project "shop":  app VM (replaced each deploy) ──5432──► shop-postgres VM (+ volume, fixed IP)
                                                └─6379──► shop-redis VM    (+ volume, fixed IP)
```

| # | Item | Mark | Code |
|---|---|---|---|
| 2A ✅ | **Durable VMs + volumes.** Volumes are sparse ext4 files in `/var/lib/cloud-agent/volumes/`, attached as `/dev/vdb`, never deleted with the VM. VM specs are saved; `service` VMs boot again when the host agent starts. Fixed index, tap and IP per service VM | 🔵 | D3; `firecracker` `DriveSpec`; host agent `volumes.rs`, `specs.rs`, reserved indexes in `Inner` |
| 2A+ ✅ | **App volumes** (Ample's persistent disk): `volumes = [{ mount = "/data", size = "1G" }]`, kept across deploys | 🔵 | same API; the deploy attaches the project's volume |
| 2B ✅ | **App → database network:** iptables ACCEPT on (app tap → db tap, engine port) above the VM-to-VM DROP; added and removed with the app VM | 🔵 | `network::allow_link/revoke_link`; host agent applies the links in `CreateVmRequest.links` |
| 2C ✅ | **Postgres 18 + pgvector** image (`postgres18`, `images/ca-postgres.sh`; planned as 17). On first boot it initialises the data directory on the volume, creates the database and user from `/etc/ca/service.env`, and listens only on its IP; `pg_hba` admits only the app's IP | 🔵 | `images/`; guest `/ready?check=pg` |
| 2C ✅ | **Provisioning:** job `provision_service`. A deploy waits until its databases are ready, then injects `DATABASE_URL` (credentials stay stable, from D4) | 🟢 control plane / 🔵 real | `services` gets `trait Backend { Shared, Vm }`; table `service_instances` gets `vm_id, volume, ip, port, size, secret_ref`; `api/src/secrets.rs` |
| 2C ✅ | **Reconcile repairs:** a missing or exited database VM boots again on the same volume (never marked `failed`) | 🟢 / 🔵 | `reconcile.rs`: branch for service VMs |
| 2C ✅ | **pgvector:** the analyzer detects `pgvector`, `langchain`, Prisma `vector`; the extension is enabled, also on the shared cluster | 🟢 | `analyzer`; `services/postgres.rs` |
| 2D ✅ | **Valkey 9** (planned as 8): 256 MiB, password, AOF on the volume, `REDIS_URL` | 🔵 | `valkey9`, `images/ca-valkey.sh`; `services/vm.rs` |
| 2E ✅ | **MySQL 8.4:** `DATABASE_URL=mysql://…` | 🔵 | `images/mysql84.sh`; `services/mysql.rs` |
| 2F ✅ | **FerretDB 2** on Postgres + DocumentDB, `MONGODB_URI` | 🔵 | `images/ferretdb2.sh`; `services/mongo.rs` |
| 2G ✅ | **Backups:** nightly dumps (`pg_dump`, `mysqldump`, Valkey RDB) to `CA_BACKUP_DIR` with 7-day retention; `ca services restore`, resize, delete only with `--confirm`; deleting a project asks whether to keep the data | 🔵 | job `backup`; uses `/exec` → needs D2 exec (pulled forward from 5) |
| 2I ✅ | **App size:** `ca deploy --memory 1024 --cpus 2` (also MCP), saved per project, limits `CA_MAX_APP_MEM_MIB` / `CA_MAX_APP_VCPUS` | 🔵 | migration `0005`; `deploy.rs`, `routes.rs` |
| 2J ✅ | **Out of memory:** error code `out_of_memory` on a failed deploy, a `warning` on a running one, with the size to try | 🔵 | guest `/health` (`oom_kills`); host agent `/ready`; `reconcile.rs` |
| 2H (round 3) | **Blob storage:** see below | 🔵 | `services/storage.rs`; `api/src/storage.rs` |
| — ✅ | **Interface:** `ca services`, `GET/POST /projects/{n}/services`, MCP `list_services`, `provision_service`, `get_service` (password hidden), `service_logs` | 🟢 | `routes.rs`, `cli`, `mcp` |

**Tests:**
- The fake host agent gains volumes and service VMs.
- Control-plane tests: provisioning, a redeploy keeping the same credentials, reconcile repair,
  delete with and without data.
- Manual (`Phase_2_Databases.md`):
  - a row survives an app redeploy, a database VM restart, a host agent restart and a host
    reboot;
  - project B can't reach A's database;
  - pgvector works;
  - backup and restore work.

### Round 3 (next): blob storage

Moved here from Phase 6. Reason: web apps normally keep photos and files in blob storage and only
their address in the database. It keeps app VMs stateless: no downtime on a deploy, several VMs can
share the files, and the browser can load them directly.

```
 browser ──(upload / download link)──► storage service (one per host) ◄── S3 API ── app VM "shop"
                                         bucket "shop", bucket "blog" …               └─► shop-postgres
                                                                                  (stores only the key)
```

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **One shared storage service per host:** Garage (open source, S3-compatible) in its own durable VM, its data on a volume. Not one per app: a bucket costs almost nothing, a VM costs memory. Started when the first project needs it | 🔵 | image target `garage` in `images/build-runtime.sh`, `images/ca-garage.sh`; durable VMs and volumes from 2A |
| 2 | **A private bucket and key per project.** A key only opens its own bucket; it is stored encrypted, like database passwords. Created when the analyzer finds an S3 library (it already detects `boto3`, `@aws-sdk/client-s3`, `multer-s3`) or with `ca storage NAME add` | 🔵 | `api/src/storage.rs` (Garage admin API); a new migration; `secrets.rs` |
| 3 | **Injected like a database:** `S3_ENDPOINT`, `S3_REGION`, `S3_BUCKET`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, and the `AWS_*` names the SDKs read by themselves | 🟢 | `services/storage.rs` (a stub today); `deploy.rs` |
| 4 | **Network:** only app VMs of projects with a bucket can reach the service, and only its S3 port. The admin port is for the control plane alone | 🔵 | `links` from 2B |
| 5 | **Upload and download links** (presigned URLs), so files don't pass through the app. The address is part of the signature, so the app needs a second one that browsers can reach: `S3_PUBLIC_ENDPOINT`. In this round it works from the dev machine; from the internet it needs the edge proxy (Phase 3) | 🔵 | made by the app's S3 library; CORS rule set on each bucket |
| 6 | **Interface:** `ca storage NAME [add \| show \| remove --delete-data --confirm]`, REST, MCP. Deleting a project keeps its files unless asked, as for databases | 🟢 | `routes.rs`, `cli`, `mcp` |
| 7 | **Size limit per project,** so one project can't fill the disk | 🔵 | Garage bucket quota; a `CA_…` setting |
| 8 | **Example:** a photo app (Postgres + bucket) | 🔵 | `examples/python-photos` |

**Build order:** image and start script (1) → buckets, keys and quota (2, 7) → env and links (3, 4) →
CLI, REST, MCP (6) → example and browser links (5, 8) → docs.

**Tests:**
- Control plane, against a fake Garage admin API: a bucket and key are created once and reused on a
  redeploy, the key never shows in the API, delete with and without data, the service VM is repaired
  by reconcile.
- Manual (`phase_Tests/Phase_2_Round_3.md`, with tick boxes):
  - photos survive a redeploy, a restart of the storage VM and a restart of the host agent;
  - project B can't read project A's bucket, and a project without a bucket can't reach the service;
  - an upload and a download link work in the browser;
  - an upload over the size limit is refused.

**Done when:** the photo app deploys with no extra settings, and all the checks above pass.

**Not in this round:** public buckets and a CDN (Phase 7), storage on several hosts (Phase 7), billing
by GB (Phase 8). If that one VM is down, no project on the host can reach its files.

**To decide at the start:**
- The Garage version. Its licence (AGPL) allows offering it as a service; changes to Garage itself
  would have to be published, so we run it unmodified.
- The default size limit per project.
- Backups: a copy of the storage volume holds *every* project's files, so it can't restore just one
  project. Either leave it to the operator, or copy bucket by bucket.

---

## Phase 3: Real deploys

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Source upload:** `POST /projects/{n}/source` (tar.gz, max 200 MB); the CLI and MCP pack the folder. **Never uploaded:** `.env*` (except `.env.example`), `*.pem`, `*.key`, `*.p12`, `.git/`, `node_modules/`, `.venv/`, credential folders. Sources are stored in `sources/<sha256>/` | 🟢 | `api/src/source.rs`; `cli` packer (crate `tar` + `flate2` + `ignore`) |
| 2 | **No-op redeploys:** if the source hash, config and env are all unchanged, return `unchanged: true` with the live URL (`--force` rebuilds). **`execution_key`** on mutating calls: the same key within 24 h returns the first result | 🟢 | table `idempotency(key, response)`; deploy compares the hash |
| 3 | **Plan file `cloud-agent.toml`:** `ca plan --write` writes the analyzer's result (services, web and worker processes, volumes, env names); `ca up` creates or updates everything in dependency order (databases → web/workers → domains). The file wins over detection | 🟢 | `analyzer::plan`; `proto::PlanFile` (crate `toml`); job `up` |
| 4 | **Zero-downtime:** boot the new VM, health-check it, switch the proxy, then stop the old one. If the new one fails, the old one keeps serving | 🔵 | the order is done since 1.5 (`deploy.rs`); left: the proxy switch (item 7) |
| 5 | **Rollback:** `POST /projects/{n}/rollback [--to id]` redeploys a previous healthy artifact (no rebuild; data is not rolled back) | 🟢 / 🔵 | keep the last 5 artifacts per project |
| 6 | **Env vars:** `GET/PUT/DELETE /projects/{n}/env`, `--env KEY=VAL`, `--env-file`; encrypted (D4); merged with the service URLs | 🟢 | `secrets.rs` |
| 7 | **Edge proxy:** register `name.<CA_APPS_DOMAIN>` → `guest_ip:port` with Caddy's admin API on a healthy deploy, remove it on stop. WebSockets, streaming and 15-minute timeouts | 🟢 (Caddy on localhost) | `api/src/edge.rs`; `deploy/Caddyfile` |
| 8 | **Custom domains:** `ca domain add <app> www.example.com` prints the DNS target, checks the DNS record, then TLS through Caddy on-demand (the `ask` endpoint `/internal/domains/check` already sketched in `deploy/Caddyfile.example`) | 🟠 public IP + domain | table `domains`; route `/internal/domains/check` |

**Tests:**
- Packer exclusions (fixtures with `.env` and `.pem`).
- Hash and no-op behaviour; idempotency keys.
- `up` ordering (fake host agent).
- Rollback picks the right artifact.
- Edge registration against a real local Caddy.

---

## Phase 4: Agent interface

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **OpenAPI 3.1** generated from the routes, served at `/openapi.json` | 🟢 | crate `utoipa` on the `api` routes and the `proto` types |
| 2 | **Remote MCP** (Streamable HTTP) at `/mcp` on the control plane; every CLI command is a tool (`deploy`, `up`, `plan`, `logs`, `env`, `services`, `domain`, `job`, `bucket`, `server`, `rollback` …); each takes `execution_key`. Bearer token until Phase 6 | 🟢 | `crates/mcp` becomes a library used by stdio `ca-mcp` and the `/mcp` route (moving to the official `rmcp` SDK) |
| 3 | **Structured errors:** `{code, stage, message, hint, log_tail}`, e.g. `ModuleNotFoundError` → "add X to requirements.txt"; "database starting" → `retry_after` | 🟢 | `api/src/hints.rs` (pattern table over build and runtime logs) |
| 4 | **A2A 1.0** endpoint (`SendMessage`, `GetTask`, `CancelTask`), with every MCP tool as a skill and `/.well-known/agent-card.json` | 🟢 | `api/src/a2a.rs`; tasks = the existing jobs |
| 5 | **Discovery:** `AGENTS.md`, `llms.txt`, MCP server card, agent skill files for Claude Code, Cursor and Codex | 🟢 | `docs/agents/`, served by the API |

---

## Phase 5: Isolation

Database VMs hold user data, so this must be done before any outside user gets access.

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Jailer** for every VM: chroot, its own UID, cgroups v2 (CPU and memory limits), seccomp | 🔵 | `firecracker::jailer`; host agent paths move into the chroot |
| 2 | **vsock device** + guest agent over vsock; `/exec` and `/logs` only over vsock | 🔵 | D2, D3 |
| 3 | **Egress limits** per VM (rate limit, block port 25 except through our mail relay) | 🔵 | `network` (tc + iptables) |
| 4 | Admin API (`/admin/*`) separated from the user API | 🟢 | `routes.rs` |

---

## Phase 6: Platform

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Accounts, workspaces, scoped tokens:** users, workspaces, members. OAuth 2.1 server (authorization code + PKCE, dynamic client registration, client credentials), access tokens that last at most 15 minutes. Scopes: `servers:*`, `volumes:*`, `databases:*`, `buckets:*`, `email:*`, `jobs:*`, `tokens:*`, `budgets:read`. Remote MCP and the API require a token | 🟢 | Ory Hydra (OAuth) + our login and consent, or a minimal built-in server; `auth.rs` checks JWT scopes; D5 filters by workspace |
| 2 | **Agent signup without a person:** `POST /v1/auth/signup {name, request_key}` returns a token and a claim URL; the same request within 10 minutes returns the same answer. Unclaimed accounts are deleted after 48 h (job). Claim by a 6-digit email code. One-time connect codes | 🟢 (🟠 email) | `api/src/signup.rs`; cleanup job; rate limits per IP |
| 3 | **Scheduled jobs:** `ca job create` with cron + time zone, or `--every 15m`. Either an HTTP request to the app with an `Ample-Job-Token`-style header (`CA_JOB_TOKEN`), or a command through `/exec`. Retries with backoff, run history, `ca job run --wait` | 🟢 HTTP / 🔵 command | table `cron_jobs`, `cron_runs`; a scheduler loop enqueues `cron_run` jobs into the Phase 1 queue (crates `cron`, `chrono-tz`) |
| 4 | **Raw machines:** `ca server create --template ubuntu-24.04`, `ca server exec`, `ca service start <cmd> --port` (supervised, with a URL) | 🔵 | `kind = server`; D2 exec; systemd units written over exec |
| 5 | **Object storage:** moved to Phase 2, round 3 | — | — |
| 6 | **More languages:** runtime images and build recipes for Go, Rust, Ruby, PHP, Java (JVM), .NET, Elixir | 🔵 | `images/`; `analyzer` detection per language |
| 7 | **Recipe catalogue:** a recipe = detection rules + image + build/start commands + a test app. `ca recipes search`. Start with ~20 verified recipes (Next.js, Vite, Express, NestJS, FastAPI, Django, Flask, Rails, Laravel, Spring Boot, Go net/http, Axum, Phoenix, ASP.NET, static …), each with a fixture and a real-VM test | 🟣 | `recipes/*.toml`; the analyzer loads recipes instead of hard-coded rules |

---

## Phase 7: Scale

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Idle sleep / wake:** after N minutes without requests, snapshot and stop the app VM; the proxy holds the next request, restores the snapshot (target under 1 s) and forwards it. `ca-awake -- <cmd>` marks background work so the VM isn't put to sleep | 🔵 | snapshot restore in `firecracker`; host agent `sleep/wake`; a small wake proxy in front of Caddy (`crates/edge`) |
| 2 | **Multiple hosts:** host agents register and heartbeat with free CPU and RAM; the scheduler bin-packs; database VMs stay on their volume's host | 🟢 (two host agents on one machine) / 🟠 real servers | `scheduler`; table `hosts` (exists) |
| 3 | **Regions:** `region` on hosts and projects, chosen automatically (default `us`) | 🟠 servers in two regions | `scheduler` |
| 4 | **CDN:** cache headers + a caching proxy for static sites and public buckets; or a provider in front | 🟢 proxy / 🟠 provider | `crates/edge` |

---

## Phase 8: Business

| # | Item | Mark | Code |
|---|---|---|---|
| 1 | **Usage metering:** VM-hours by size, GB of volume and storage, emails, builds | 🟢 | table `usage_events`; hourly job |
| 2 | **Plans and limits:** Free (2 apps), Pro (10), Scale (50), enforced on create and deploy. Premium: automatic backups with longer history, larger app sizes | 🟢 | `plans` config; checks in `routes.rs` |
| 3 | **Spending cap, on by default:** at the cap, apps pause (sleep, Phase 7) and are never billed beyond it; `budgets:read` | 🟢 | budget job + pause through the host agent |
| 4 | **Payments:** Stripe customers, subscriptions, usage reporting | 🟠 Stripe account | `api/src/billing.rs` |
| 5 | **Transactional email:** `POST /email/send`, a verified sender per app, MJML/HTML templates with preview, automatic DKIM/SPF/DMARC records, quotas, bounce handling | 🟠 SES/Postmark/Resend + DNS | `services/email.rs` (crate `mrml` for MJML); dev mailbox until then |
| 6 | **Abuse controls:** card or phone check before always-on apps, CPU patterns typical of mining, new-domain phishing checks, suspension | 🟣 | `api/src/abuse.rs` + manual review |

## Later

- **Graceful shutdown:** on a deploy, ask the old app to stop (SIGTERM) and let it finish its open
  requests for up to ~30 s before its VM is removed; keep its database links until then. Today the old
  VM is stopped at once. Most useful together with the edge proxy (Phase 3, item 7).
- Database replication and failover, point-in-time restore (WAL-G to S3).
- Dashboard (Next.js).
- Auth service for deployed apps (an OIDC issuer per project).
- Preview environments per branch.

---

## Order and dependencies

```
1 ✅ ─► 1.5 ✅ ─► 2 ─► 3 ─► 4 ─► 5 ─► 6 ─► 7 ─► 8
         │      │    │              │    └─ sleep needs snapshots + the edge proxy (3)
         │      │    │              └─ raw servers and command jobs need exec (5)
         │      │    └─ rollback and no-op need build artifacts (1.5)
         │      └─ volumes and durable VMs (2A) are reused by app volumes, sleep and raw servers
         └─ readiness checks are reused for database readiness (2)
```

Inside Phase 2: round 1 ✅ (Postgres, Valkey) → round 2 built, being checked (MySQL, MongoDB apps,
backups, app volumes, app size) → **round 3 next (blob storage)** → Phase 3. Round 3 reuses durable
VMs, volumes, links and secrets from round 1; its browser links become public with Phase 3's proxy.

If you want to put something in front of outside users sooner, swap 5 and 4: isolation first.

## Risks

- **Size:** this is many weeks of work. Each phase is shippable on its own; stop whenever the
  product is good enough for its niche, as the startup plan advises.
- **Memory:** a database VM needs about 200–500 MiB idle, so plan RAM per host. `shared` mode
  stays for the free tier.
- **Data loss** is the worst failure a host can have. Backups exist (2G) but automatic ones are off
  by default, so until they are switched on, users must make them by hand.
- **One host has no redundancy** until Phase 7, and no database failover until "Later".
- **Firecracker testing:** everything marked 🔵 needs your sudo runs. Each phase's
  `phase_Tests` guide lists them.
- **External services (🟠):** the code works locally, but going live needs your accounts and
  money, and a public server.

## Where the old step numbers went

| Old | Now |
|---|---|
| 1 Foundations | Phase 1 ✅ |
| 5 Dependency install, 6 health checks | Phase 1.5 (zero-downtime switching: Phase 3) |
| 4, 7, 8, 9 Upload, rollback, env, edge | Phase 3 |
| 10, 11 MCP tools, structured errors | Phase 4 |
| 12 Jailer + vsock | Phase 5 |
| 13 Shared Valkey | replaced by 2D (Valkey in its own VM) |
| "Later": FerretDB, storage, email, OAuth, snapshots, multi-host | 2F, 2 (round 3), 8, 6, 7, 7 |
