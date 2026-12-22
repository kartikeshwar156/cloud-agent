cloud-agent: features built so far
==================================

Updated after every phase. Each section lists what that phase added; together they describe
what cloud-agent can do today. Full plan: Notes/Phase_Based_Plan.md. Manual checks for each
phase: phase_Tests/.

Last updated: Phase 2, round 4 (branch phase-2-round-4; manual checks still to be run)


## In the code today (summary)

Languages and images
- Node, TypeScript, Python and static sites.
- Runtime images python312 (Python 3.12) and node22 (Node 22).
- Database images postgres18 (PostgreSQL 18 + pgvector), valkey9 (Valkey 9), mysql84
  (MySQL 8.4) and ferretdb2 (FerretDB 2, for MongoDB apps).
- Storage image garage2 (Garage 2.6, S3-compatible).

Deploying
- Analyze a repo: runtime, start command, port, build command, which services it needs.
- Create a project, deploy it, stop it, delete it (keeping or deleting its data).
- Build in a throwaway build VM (pip / npm install, npm run build); --build, --no-build.
- Web apps (with a port) and workers (no port, --kind worker).
- Memory and CPUs of an app: --memory 1024 --cpus 2 (default 512 MB, 1 CPU), kept for later
  deploys.
- Health check before "running"; the old version keeps serving until the new one is healthy.
- Deployment history with statuses: queued, provisioning, building, booting, running,
  failed, stopped, cancelled.

Logs and errors
- Build, runtime and deploy logs, also for older deployments.
- An app that runs out of memory is reported, with the --memory to try: as the reason a deploy
  failed, or as a warning in `ca status`.
- Error codes with hints; --format json; exit codes 0 live / 1 failed / 2 needs input.

Databases
- A database VM per project, started automatically when the app needs it:
  PostgreSQL 18 + pgvector (DATABASE_URL, PG*), Valkey 9 for Redis apps (REDIS_URL),
  MySQL 8.4 (DATABASE_URL, MYSQL_*) and FerretDB 2 for MongoDB apps (MONGODB_URI).
- The data is on a volume and survives redeploys, crashes and restarts; same IP every time.
- Only the project's own app VMs can reach its database (one firewall link per port).
- Passwords are random per project and stored encrypted; the API shows them masked.
- `ca services` to list, add, inspect, read the console of, resize, and remove databases.
- Reconcile creates a missing database VM again on its volume and IP (not one that is being deleted).
- Optional: the Phase 1 shared Postgres server (CA_SERVICES_MODE=shared).

File storage (blob storage)
- A private S3-compatible bucket per project for photos and uploads, made automatically when the
  app uses an S3 library (boto3, @aws-sdk/client-s3, ...), or with `ca storage NAME add`.
- The app gets S3_ENDPOINT, S3_BUCKET, its key and the AWS_* names; S3 libraries need no settings.
- Upload and download links: the browser sends and loads files directly, not through the app.
- A size limit per project (1 GB; `ca storage NAME add --limit 5G`), changed without a redeploy.
- A project's key opens only its own bucket; a project without a bucket can't reach the storage.
- One storage VM for all projects, started for the first bucket, removed after the last one.
- Files survive redeploys, crashes and restarts, and are deleted only with --delete-data.

Backups
- By hand: `ca backups NAME create`, for databases and app volumes; kept for 7 days.
- Automatic daily backups are built but off by default (a premium feature later).
- Restore with one command; the replaced data is backed up first, so it can be undone.
- Backups outlive the project: deleted data can be brought back until they expire.

App volumes
- A disk for the app itself (`ca volume NAME add /data`), kept across deploys: uploads, SQLite.
- If a new version is broken, the old one gets the disk back and runs again.
- Volumes of apps and databases can grow (not shrink).

Infrastructure
- Firecracker microVMs, one per deployment.
- One network per VM, NAT to the internet, VMs isolated from each other.
- Host agent (root, :7070): VMs, builds, health probes, volumes, backups.
- VMs run independently of the host agent and the control plane: closing, crashing or updating
  either stops no VM. The next host agent takes the running VMs over.
- After a reboot or power cut, databases and apps start again by themselves, databases first.
- Durable VMs (databases) are also booted again whenever they crash (with backoff).
- Kill switch: `ca stop-all --confirm` stops every VM and keeps all data; a project starts again only
  with its next deploy.
- systemd services for the host agent and the control plane (scripts/install-services.sh), or two
  terminals for development.
- Control plane (ca-api, :8080): state in Postgres, deploy job queue, crash recovery,
  reconcile every 30 s.
- Guest agent inside each VM: /health, /ready.

Interfaces
- CLI `ca`: analyze, create, deploy, deployments, status, logs, stop, services, volume,
  storage, backups, delete, projects, vms, stop-all.
- MCP server (stdio), 18 tools, so Claude Code can deploy and manage databases, storage and backups.
- Optional shared API token.

Not yet: file links that work from the internet, backups of stored files, backups on another
machine, source uploads, domains/TLS, accounts, billing (see the end of this file).


## Concepts and technologies used

Virtualization
- Firecracker microVMs (KVM): every deployment and every build runs in its own lightweight
  VM with its own kernel, so apps cannot see each other or the host.
- Firecracker REST API over a Unix socket: the host agent configures kernel, disk, network
  and CPU/memory, then starts the VM by sending JSON requests to that socket.
- Python virtualenv per app (/app/.venv): the build installs dependencies there instead of
  the system Python, so they never clash with packages the image got from apt.
- Copy-on-boot root disks (ext4 images): each VM gets its own copy of a runtime image, so the
  original image is never changed and a VM can be thrown away safely.
- chroot: images/build-runtime.sh mounts the base disk and runs apt inside it as if it were
  that system, to install Python or Node into the image.
- systemd units in the guest: the app, the build, networking and the guest agent run as
  services; Restart=always restarts a crashed app, and NRestarts tells us if it keeps crashing.
- Volumes: a sparse ext4 file per database (space is used only when written), attached to the
  VM as a second Firecracker drive and mounted by filesystem UUID; the app waits for it
  (systemd RequiresMountsFor).
- Re-adopting processes: a VM's process id and start time are saved. A new host agent opens a pidfd
  (a handle that always means this one process) and watches and stops the VM with it, although it is not
  its parent. The start time shows whether the id was given to another program meanwhile.
- Desired state and marks: what is stopped on purpose is written down before it is stopped, so the
  parts that repair things (reconcile, the host agent's start) leave it alone.
- systemd services: KillMode=process lets the VMs live on when the host agent's service restarts.
- Durable VMs and a supervisor: the host agent saves the VM's request to disk, checks every
  2 s, and boots an exited VM again with exponential backoff (2 s doubling to 2 min).
- Graceful shutdown: Ctrl-Alt-Del through the Firecracker API lets the guest's systemd stop
  the database cleanly; it is killed only after a 20 s grace period.
- Parked VMs: for an app with a volume, the old VM is shut down but its disk and IP are kept
  until the new version is healthy, so it can be started again as it was.
- Pausing a VM (Firecracker API): its CPUs stop for some milliseconds while its volume is copied,
  so the copy shows one single moment.
- Sessions and signals: each Firecracker runs in its own session (setsid), so neither Ctrl-C nor
  closing the terminal reaches it.

Networking
- TAP devices: a virtual network cable per VM (fc-tapN), one end in the VM, one on the host.
- Small subnets (/30 per VM): VM N gets 172.16.N.2, the host side 172.16.N.1; the IP is
  derived from the VM's MAC address, so no DHCP is needed.
- NAT (iptables MASQUERADE) and IP forwarding: VM traffic leaves through the host's network
  under the host's IP, which is how builds download packages.
- Firewall rules (iptables FORWARD): VM-to-VM traffic is dropped; only replies to
  connections a VM started come back in (connection tracking, RELATED,ESTABLISHED).
- Allow-list links (iptables chain CA-LINKS, checked before the DROP): one rule per
  app VM -> database VM and port, for new connections only; removed with either VM.

Control plane design
- Control plane / host agent split: ca-api decides what should run, the root host agent on
  each machine makes it run; only the small agent needs root.
- State machine: each deployment moves queued -> provisioning -> building -> booting ->
  running / failed / stopped / cancelled; a transition only succeeds from the expected state.
- Job queue in Postgres (SELECT ... FOR UPDATE SKIP LOCKED): several workers take deploy jobs
  without taking the same one twice; at most one running job per project.
- Crash recovery: on start, jobs left in an in-progress state by a crash are queued again.
- Reconciliation loop: every 30 s ca-api compares its records with the VMs the host agents
  really run and marks lost VMs (desired state vs actual state, as in Kubernetes).
- Idempotent requests: a repeated build request with the same id joins the running build
  (tokio watch channel) instead of starting a second one; creating a volume or database VM
  that exists returns the existing one.
- Self-healing: reconcile notices a missing database VM and creates it again with the same
  network index (same IP) and volume, so running apps keep their DATABASE_URL.
- Database migrations (sqlx): numbered SQL files applied at start; applied ones are never
  edited, changes go in a new file.

Deploy pipeline
- Static analysis of the repo: the analyzer reads package.json, lockfiles, requirements.txt,
  pyproject.toml, etc. to pick the runtime, image, build and start command, port and needs.
- Build artifacts: the build VM installs dependencies; its disk, cleaned up, becomes the
  artifact the app VM boots from (build once, run the result).
- Health checks with timeout: probe every 500 ms until the app answers on its port (web) or
  stays up without restarts (worker), or the timeout passes.
- Blue-green style switch: the old deployment keeps serving until the new one is healthy,
  then the old one is retired.
- Stop-then-start switch with rollback, only for apps with a volume: one disk can be attached to
  one VM only, so the old VM hands it over, and gets it back if the new version fails.

Rust and libraries
- Rust workspace of crates (api, hostagent, firecracker, network, builder, analyzer,
  services, proto, cli, mcp, guest), with shared types in proto.
- tokio (async runtime): many VMs, builds and probes run at the same time on few threads.
- axum (HTTP server) for ca-api and the host agent; reqwest (HTTP client) between them.
- sqlx + PostgreSQL: control-plane state, logs and the job queue.
- serde / JSON: every API request and response is a typed struct shared through proto.
- Static musl binary for the guest agent: runs in any image without its own libraries.

Errors and interfaces
- Structured errors: each failure has a machine-readable code and a hint ({error, code,
  hint}); a Coded error travels inside anyhow so the code survives up to the API.
- CLI exit codes and --format json: scripts and agents can tell live (0), failed (1) and
  needs input (2) apart without parsing text.
- MCP (Model Context Protocol) over stdio: JSON-RPC tools that let Claude Code analyze,
  deploy and read logs.
- Bearer token auth (optional CA_API_TOKEN) on the control-plane API.

Databases for apps
- Database per tenant, in its own VM: each project's PostgreSQL, Valkey, MySQL or FerretDB runs in a
  separate microVM, so one project's load or bug cannot reach another's data.
- Start scripts as the VM's app (ca-postgres, ca-valkey, ca-mysql, ca-ferretdb): first boot runs initdb on the
  volume; every start creates the role/database if missing, sets the password, enables
  pgvector, then writes a readiness marker file (/run/ca-ready).
- pgvector: a Postgres extension that stores embeddings (vectors) and finds the nearest ones
  (`<->`), used by AI apps; enabled in every app database.
- Valkey: the BSD-licensed fork of Redis; append-only file (AOF) on the volume for
  durability, a password, and a memory limit with no eviction.
- FerretDB: an open-source server that speaks MongoDB's protocol and translates it to Postgres with
  the DocumentDB extension; used because MongoDB's licence forbids offering MongoDB as a service.
- Crash-consistent backups: a copy of the whole disk at one moment, as after a power cut. Every
  engine's own crash recovery (write-ahead / redo log) makes it usable, so one method works for all.
- Sparse copies and reflinks (cp --sparse --reflink=auto): only used blocks are copied, and on
  filesystems that can share blocks the copy is instant.
- Filesystem check (e2fsck) on every copy: replays the journal and refuses a damaged backup.
- Online address, offline disk: for a restore or resize the database VM is stopped, its disk changed,
  and it is booted on the same IP; apps just reconnect. resize2fs grows the filesystem.
- Retention: old backups are deleted after 7 days, but never the newest one of a live volume.
- Encryption at rest for secrets: AES-256-GCM (ring) with a random nonce per value and the
  scope/name as associated data, so a ciphertext cannot be moved to another secret.
- Readiness via marker file: the guest agent's /ready?check=file: (limited to /run/) plus a
  TCP check from the host decide when a database is ready.
- Shared mode (CA_SERVICES_MODE=shared): a separate role and database per project on one
  shared Postgres server, the Phase 1 way.

File storage
- Object (blob) storage: files are kept by name in a bucket and read over HTTP, and the database
  stores only the name. The app VM keeps no files, so it can be replaced at any time.
- S3 API: the interface Amazon made and most storage services copy, so normal S3 libraries work.
- Garage: an open-source S3 server; we run it unmodified (AGPL) and control it over its admin API.
- Shared service, separated by keys: all buckets are in one VM (a bucket costs almost nothing, a VM
  costs memory), and each project's key opens only its own bucket.
- Presigned URLs (upload/download links): the app signs an address for one file and a few minutes
  with its key; the browser uses it directly and never sees the key.
- AWS Signature Version 4: every S3 request is signed with HMAC-SHA256; ca-api signs its own requests
  to empty a bucket before deleting it.
- CORS: each bucket tells browsers that pages from other addresses may use its links.
- Quota: Garage itself refuses an upload that would go over the project's limit.

Testing
- Unit tests per crate plus control-plane tests against a fake host agent (simulates builds,
  boots, health results, volumes, backups, durable VMs, missing images and failures), a fake
  Garage, and a scratch
  Postgres database.


------------------------------------------------------------------
Phase 0: Prototype (before the phases)
------------------------------------------------------------------

MicroVMs
- Boots apps in Firecracker microVMs: start, stop, pause/resume, snapshot.
- Each VM gets a copy of the base Ubuntu 24.04 disk; the original is never changed.

Networking
- One tap device and one small /30 network per VM (fc-tapN, 172.16.N.0/30).
- NAT, so VMs can reach the internet through the host.
- VMs cannot talk to each other (firewall rule between tap devices).

Repo analyzer
- Detects the runtime (Node, TypeScript, Python, static sites), the start command and port.
- Detects what the app needs: SQL / NoSQL databases, cache, storage, email, auth.

Host agent (runs as root, :7070)
- HTTP API to create, list and delete VMs on this machine.

Control plane (ca-api, :8080)
- Projects: create, list, deploy, stop.
- Postgres per project on a shared Postgres server: its own role, database and
  DATABASE_URL injected into the app.

Interfaces
- CLI `ca`: analyze, create, deploy, deployments, status, logs, stop, projects.
- MCP server (stdio) with 8 tools: analyze_project, create_project, deploy, list_projects,
  list_deployments, get_status, get_logs, stop. Claude Code can deploy apps with it.
- Optional shared bearer token (CA_API_TOKEN).

Guest agent
- A small program inside every VM that answers /health.


------------------------------------------------------------------
Phase 1: Foundations
------------------------------------------------------------------

- All control-plane state is stored in Postgres (CA_DATABASE_URL), so it survives restarts.
- Database migrations run automatically when ca-api starts.
- Deploys are background jobs in a Postgres queue (SKIP LOCKED): several deploy workers,
  at most one running deploy per project.
- Crash recovery: deploys interrupted by a ca-api crash are picked up again on restart.
- Reconcile: on start and every 30 s, ca-api compares its records with the VMs the host
  agents actually run, and marks lost VMs.
- Deployment history per project, with statuses.
- 23 automated tests.


------------------------------------------------------------------
Phase 1.5: Build and run real apps
------------------------------------------------------------------

Real builds
- Dependencies are installed in a separate, throwaway build VM before the app runs:
    Python: pip install -r requirements.txt (or pip install . / pipenv), into a virtualenv
            at /app/.venv; the app runs with /app/.venv/bin first on PATH
    Node:   npm ci (or npm install), then npm run build if the project has a build script
- The finished build VM disk becomes the artifact; the app VM boots from it.
- A bad install script cannot touch the host; it runs inside the build VM.
- Overrides: `ca deploy --build "<command>"` or `--no-build`.
- Build timeout (CA_BUILD_TIMEOUT_SECS, default 900 s).

Runtime images
- `sudo images/build-runtime.sh python312|node22` makes an image: base Ubuntu plus the
  language, pip/npm, and build tools (gcc, make, pkg-config, libpq) for native packages.
- python312 = Python 3.12; node22 = latest Node 22 from nodejs.org (checksum verified).
- The analyzer picks the image from the project's runtime.

Health checks
- A deploy is "running" only after it passes its health check (CA_HEALTH_TIMEOUT_SECS, 90 s).
- Web apps: the host must be able to connect to the app's port. If the app listens only on
  127.0.0.1, the error says "bind to 0.0.0.0".
- Workers: the process must stay up without restarting (CA_WORKER_STABLE_SECS, 10 s).
- On failure the last console lines are saved and shown in the error.

Safer deploys
- The old deployment keeps serving until the new one is healthy; only then is the old VM
  removed. A broken deploy no longer takes the app down.

Workers
- `ca deploy --kind worker`: background processes with no port.

Logs
- `ca logs <app> --kind build|runtime|deploy`, `--deployment <id>`, `--lines N`.
- Build logs are stored in Postgres, so they can be read after the build VM is gone.

Errors for agents and scripts
- Every failure has a code (build_failed, boot_failed, health_check_failed, no_start_command,
  image_missing, no_capacity, vm_lost, ...) and a hint.
- `--format json` (or CA_FORMAT=json): one JSON document on stdout.
- Exit codes: 0 live, 1 failed, 2 needs your input.
- `ca deploy` and the MCP deploy tool wait for the result; MCP reports failures as errors.

Reliability
- New status "building" (queued -> provisioning -> building -> booting -> running).
- Builds interrupted by a ca-api crash are queued again; a repeated build request joins the
  build already running instead of starting a second one.

Database migration 0002
- deployments: kind, error_code, build (build summary).
- New table deployment_logs.
- workspace column on projects and jobs (prepared for accounts later).

Guest agent
- /ready?check=tcp:PORT and restart count, used by the health checks.

Examples
- python-fastapi-postgres, node-express-pg, python-worker (plus hello-python).

Fixes
- VMs had no default route to the internet (network set up before the VM had its IP);
  fixed, so builds can download packages.
- pip could not upgrade packages the image's Python got from apt ("Cannot uninstall uvicorn,
  installed by debian"); Python apps now install into their own virtualenv (/app/.venv).

- 38 automated tests.


------------------------------------------------------------------
Phase 2, round 1: A database VM per project
------------------------------------------------------------------

Database VMs
- When the analyzer finds that an app needs Postgres or Redis, the deploy first starts (or
  finds) the project's database VM: <project>-postgres or <project>-valkey.
- postgres18: PostgreSQL 18 from the PGDG repository with pgvector; the app gets DATABASE_URL
  and PGHOST/PGPORT/PGUSER/PGPASSWORD/PGDATABASE. The `vector` extension is enabled.
- valkey9: Valkey 9 (Redis-compatible), AOF on, password, 256 MB; the app gets REDIS_URL,
  VALKEY_URL, REDIS_HOST/PORT/PASSWORD.
- A deploy fails with service_failed (with the database's console lines) if its database
  does not get ready within CA_SERVICE_TIMEOUT_SECS (120 s), or image_missing.
- The analyzer also detects the pgvector package (Python and Node).

Durable VMs and volumes (host agent)
- Volumes: /var/lib/cloud-agent/volumes/<id>.ext4, sparse, 1 GiB for Postgres, 512 MiB for
  Valkey; API GET/POST /volumes, DELETE refused while attached.
- Durable VMs keep their spec in /var/lib/cloud-agent/specs/, are booted again after a crash
  and when the host agent starts, with the same IP; Ctrl-C stops them cleanly (20 s).
- VM states now include "restarting"; `ca vms` shows durable, volumes and restarts.

Network links
- The app VM gets one firewall link per database (app tap -> db tap, that port); all other
  VM-to-VM traffic stays blocked. Links are restored if a database VM comes back.

Secrets
- New table secrets (migration 0003): AES-256-GCM encrypted values. Key from CA_SECRET_KEY,
  or the file ~/.config/cloud-agent/secret.key (created on first start, mode 600).
- Each database password is created once and reused on every deploy.

Interfaces
- `ca services NAME` (list), `add KIND`, `show KIND`, `logs KIND --lines N`,
  `remove KIND [--delete-data --confirm]`.
- `ca delete NAME [--delete-data --confirm]`: the databases' volumes and passwords are kept
  unless asked.
- REST: GET/POST /projects/{name}/services, GET/DELETE /projects/{name}/services/{kind},
  GET …/logs; DELETE /projects/{name}?delete_data=true.
- MCP tools list_services, provision_service, get_service, service_logs (12 tools).

Reliability
- Reconcile repairs a missing database VM on its volume and old IP ("repaired" in the report).

Examples
- python-fastapi-postgres has /notes (rows) and /vector (pgvector) to check the data.
- hello-python now also gets a Postgres VM, because its .env.example has DATABASE_URL.

Fixes
- Ctrl-C in the host agent's terminal killed the VMs at once (Firecracker was in the host
  agent's process group); now Firecracker has its own group, the host agent stops VMs
  cleanly on SIGINT/SIGTERM/SIGHUP, and stops leftover VMs of an earlier run on start.

- Delete with --delete-data also removes volumes and passwords kept by an earlier delete.

- 57 automated tests (18 control-plane).


------------------------------------------------------------------
Phase 2, round 2: MySQL, MongoDB apps, backups, app volumes, app size
------------------------------------------------------------------

New database engines
- mysql84: MySQL 8.4 LTS from repo.mysql.com, VM <project>-mysql, 2 GiB volume; the app gets
  DATABASE_URL=mysql://…, MYSQL_URL and MYSQL_HOST/PORT/USER/PASSWORD/DATABASE.
- ferretdb2: FerretDB 2.7 with PostgreSQL 17 + DocumentDB in one VM, <project>-ferretdb, 1 GiB
  volume; the app gets MONGODB_URI, MONGO_URL and MONGODB_DATABASE. Login is required.
- If a project has both Postgres and MySQL, DATABASE_URL is Postgres; MySQL is in MYSQL_URL.

Backups
- A backup is a copy of the whole volume in /var/lib/cloud-agent/backups (CA_BACKUP_DIR), made
  while the VM is paused (measured: 2 to 140 ms), then checked with e2fsck.
- Automatic backups are off by default (CA_BACKUP_INTERVAL_SECS, default 0; 86400 = daily).
- Kept CA_BACKUP_KEEP_DAYS (7, 0 = forever).
- Restore stops the VM, saves the current data as a "pre-restore" backup, puts the copy in place
  and boots the VM on the same IP. The app does not need a redeploy.
- Backups are kept after `ca delete --delete-data` until they expire, or `ca backups … delete`.

App volumes
- One per project, named <project>-data (migration 0004, table app_volumes), 1 GiB by default,
  mounted where the app wants it; system directories are refused.
- On a deploy the build runs first, then the old VM is stopped, the new one boots with the disk;
  if it is not healthy, it is removed and the old VM starts again.
- If ca-api dies in between, the deploy is repeated on start, and reconcile starts a VM that was
  left stopped.
- Removing a volume keeps its data unless --delete-data; that needs the app stopped.

Resizing
- `ca services NAME resize KIND --size 4G`, `ca volume NAME resize --size 2G`: grow only.

Memory and CPUs of an app
- `ca deploy NAME --memory 1024 --cpus 2` for web apps and workers; saved on the project
  (migration 0005), shown on each deployment as mem_mib and vcpus.
- 128 to 4096 MB and 1 to 4 CPUs; the maximum is CA_MAX_APP_MEM_MIB / CA_MAX_APP_VCPUS.
- Database VMs keep their fixed size; nothing grows by itself.

Out of memory
- The guest agent reports the kernel's count of processes killed for lack of memory; the host
  agent also recognises Node's "JavaScript heap out of memory" in the console.
- A deploy that fails this way has error_code out_of_memory. If it happens to a running app, the
  next reconcile (30 s) puts a warning on the deployment.

Host agent API
- GET/POST /backups, DELETE /backups/{id}, POST /backups/{id}/restore, POST /volumes/{id}/resize,
  POST /vms/{id}/stop and /start. One operation at a time per volume or VM; each runs to its end
  even if the caller disconnects. The guest agent has a new /sync.

Interfaces
- `ca volume NAME [add MOUNT --size S | resize --size S | remove [--delete-data --confirm]]`
- `ca backups NAME [create [KIND|volume] | restore ID --confirm | delete ID --confirm]`
- REST: /projects/{name}/volume, …/volume/resize, …/services/{kind}/resize, …/backups,
  …/backups/{id}, …/backups/{id}/restore.
- MCP tools add_volume, list_backups, create_backup, restore_backup (16 tools).

Examples
- python-mysql, python-mongo, python-notes-volume (SQLite on the app volume), python-memory
  (shows its VM's size, can use up its memory).

Changes to earlier behaviour
- MySQL and MongoDB apps used to deploy with the database "pending"; now they get a database VM,
  so the images mysql84 / ferretdb2 must be built.
- Right after a deploy, commands like `ca delete` wait until the old VM is removed instead of
  failing with "a deploy is in progress".

- 77 automated tests (27 control-plane).


------------------------------------------------------------------
Phase 2, round 3: blob storage (2026-12-20)
------------------------------------------------------------------

The storage VM
- Garage 2.6.0 (S3-compatible) in one durable VM per host, ca-storage: 512 MB, 1 CPU, a 20 GB sparse
  volume (CA_STORAGE_VOLUME_MIB; a larger value grows it).
- Started for the first bucket, removed with the last one in use. Its volume stays while it holds
  files that were kept.
- Reconcile creates it again on its volume and IP if it is lost, and removes it if no project
  uses it any more (migration 0006, table storage_nodes).
  A VM with the same name is only created once the old one is completely gone (the host agent waits).

Buckets
- One per project, app-<project>-files, private, with a key that opens only this bucket. The key is
  stored encrypted and is never shown by the API.
- A redeploy finds the same bucket and key again.
- Size limit CA_STORAGE_LIMIT_MIB (1024) for a new bucket; `--limit` changes it at once.
- Browsers may use the links from any site (CORS); without a valid link they get nothing.

What the app gets
- S3_ENDPOINT, S3_PUBLIC_ENDPOINT, S3_REGION, S3_BUCKET, S3_ACCESS_KEY_ID, S3_SECRET_ACCESS_KEY,
  and AWS_ENDPOINT_URL_S3, AWS_REGION, AWS_DEFAULT_REGION, AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY.
- Links are made with S3_PUBLIC_ENDPOINT. It is the storage VM's address, reachable from this machine
  only, until CA_STORAGE_PUBLIC_URL points to a proxy (Phase 3).

Network
- App VMs of projects with a bucket reach port 3900 (S3) only; the admin port 3903 is for the
  control plane alone.

Removing
- `ca storage NAME remove`: the app loses access at once; files and key are kept, and adding storage
  again brings them back. With --delete-data --confirm the files, bucket and key are deleted.
- `ca delete NAME` works the same way.

Interfaces
- `ca storage NAME [add --limit 5G | show | remove [--delete-data --confirm]]`
- REST: GET, PUT and DELETE /projects/{name}/storage.
- MCP tools add_storage, get_storage (18 tools).

Example
- python-photos: photos go from the browser straight to the bucket; Postgres keeps only their names.

Changes to earlier behaviour
- Apps that use an S3 library used to deploy with their storage "pending"; now they get a bucket, so
  the image garage2 must be built.

Limits
- `ca backups` does not include the files in buckets.
- While the storage VM is down, no project on the host can reach its files.

- 88 automated tests (31 control-plane). They use a fake Garage; the real one was checked by hand
  (phase_Tests/Phase_2_Round_3.md, which also says what we learned from the bugs found).


------------------------------------------------------------------
Phase 2, round 4: VMs that survive restarts (built 2026-12-20, manual checks to be run)
------------------------------------------------------------------

VMs live on their own
- Ctrl-C, a crash, a closed terminal or an update of the host agent stops no VM and cuts no connection,
  also not between an app and its database.
- Every VM is saved (/var/lib/cloud-agent/specs, readable by root only): its request, index, process id
  and start time. On start the host agent takes over those that run and boots the others again.
- The firewall links are compared with the saved VMs on start; only differences are changed.
- A pause for a backup that was cut off is ended by the next host agent.
- VMs that are running but not saved (a build, or a VM that was being removed) are stopped.

After a reboot or power cut
- Databases boot first; an app waits until its databases answer (at most 90 s). Same IPs, same data;
  an app keeps the disk it had.
- An app that can't be booted 5 times in a row is given up, and its deployment becomes `failed`.
- When the machine goes down, the host agent shuts databases and apps with a volume down cleanly.

Kill switch
- `ca stop-all --confirm`, POST /admin/stop-all. Stops all apps, workers, databases, the storage VM and
  builds, and cancels deploys in the queue or in progress.
- Databases and the storage VM are marked `stopped` first, so reconcile does not start them again; nor
  does a restart of the host agent or the machine (migration 0007).
- Data, passwords and IPs are kept. A database starts with the next deploy of its project, the storage
  VM with the next deploy of a project that has a bucket. New deploys are not blocked.

System services
- scripts/install-services.sh installs, updates and (--uninstall) removes cloud-agent-hostagent and
  cloud-agent-api. Units in deploy/, settings in /etc/cloud-agent. Updating interrupts no VM.

Changes to earlier behaviour
- Ctrl-C in terminal 1 no longer stops the VMs; use `ca stop-all --confirm` or `ca stop NAME`.
- The host agent waits at most 20 s for open requests when it ends; a running build is ended.

- 97 automated tests (34 control-plane).


------------------------------------------------------------------
Not built yet (next phases)
------------------------------------------------------------------

- Backups of the files in buckets, one project at a time.
- Phase 2, round 5: several apps per project that call each other over a fixed internal name; clear
  errors for undeclared connections; project names unique per customer; AGENTS.md with the rules for
  customers' agents.
- Graceful shutdown (after all phases): let the old app finish its requests before its VM is stopped.
- Backups on another machine or in object storage (today: same host as the data).
- Phase 3: source upload, no-op redeploys, plan file, rollback, env vars, edge proxy,
  custom domains.
- Phase 4: OpenAPI, remote MCP, A2A.   Phase 5: jailer, vsock, exec.
- Phase 6: accounts, OAuth, roles, invitations, sharing one project, history, cron jobs, more
  languages, recipes.
- Phase 7: production and scale (promote, several copies per app, spreading traffic, rolling deploys, autoscaling, sleep, multiple hosts, regions, CDN).   Phase 8: billing, plans, abuse controls.
