cloud-agent: features built so far
==================================

Updated after every phase. Each section lists what that phase added; together they describe
what cloud-agent can do today. Full plan: Notes/Phase_Based_Plan.md. Manual checks for each
phase: phase_Tests/.

Last updated: Phase 2, round 1 (branch phase-2-databases)


## In the code today (summary)

Languages and images
- Node, TypeScript, Python and static sites.
- Runtime images python312 (Python 3.12) and node22 (Node 22).
- Database images postgres18 (PostgreSQL 18 + pgvector) and valkey9 (Valkey 9).

Deploying
- Analyze a repo: runtime, start command, port, build command, which services it needs.
- Create a project, deploy it, stop it, delete it (keeping or deleting its databases' data).
- Build in a throwaway build VM (pip / npm install, npm run build); --build, --no-build.
- Web apps (with a port) and workers (no port, --kind worker).
- Health check before "running"; the old version keeps serving until the new one is healthy.
- Deployment history with statuses: queued, provisioning, building, booting, running,
  failed, stopped, cancelled.

Logs and errors
- Build, runtime and deploy logs, also for older deployments.
- Error codes with hints; --format json; exit codes 0 live / 1 failed / 2 needs input.

Databases
- A database VM per project, started automatically when the app needs it:
  PostgreSQL 18 + pgvector (DATABASE_URL, PG*) and Valkey 9 for Redis apps (REDIS_URL).
- The data is on a volume and survives redeploys, crashes and restarts; same IP every time.
- Only the project's own app VMs can reach its database (one firewall link per port).
- Passwords are random per project and stored encrypted; the API shows them masked.
- `ca services` to list, add, inspect, read the console of, and remove databases.
- Reconcile creates a missing database VM again on its volume and IP.
- Optional: the Phase 1 shared Postgres server (CA_SERVICES_MODE=shared).

Infrastructure
- Firecracker microVMs, one per deployment.
- One network per VM, NAT to the internet, VMs isolated from each other.
- Host agent (root, :7070): VMs, builds, health probes, volumes.
- Durable VMs (databases): spec saved, booted again after a crash (with backoff) and when the
  host agent starts, stopped cleanly on Ctrl-C.
- Control plane (ca-api, :8080): state in Postgres, deploy job queue, crash recovery,
  reconcile every 30 s.
- Guest agent inside each VM: /health, /ready.

Interfaces
- CLI `ca`: analyze, create, deploy, deployments, status, logs, stop, services, delete,
  projects.
- MCP server (stdio), 12 tools, so Claude Code can deploy and manage databases.
- Optional shared API token.

Not yet: MySQL, MongoDB (FerretDB), backups, uploads, domains/TLS, accounts, billing (see the
end of this file).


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
- Durable VMs and a supervisor: the host agent saves the VM's request to disk, checks every
  2 s, and boots an exited VM again with exponential backoff (2 s doubling to 2 min).
- Graceful shutdown: Ctrl-Alt-Del through the Firecracker API lets the guest's systemd stop
  the database cleanly; it is killed only after a 20 s grace period.
- Process groups and signals: each Firecracker runs in its own process group, so a terminal's
  Ctrl-C reaches only the host agent, which then stops every VM in order.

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
- Database per tenant, in its own VM: each project's PostgreSQL / Valkey runs in a separate
  microVM, so one project's load or bug cannot reach another's data.
- Start scripts as the VM's app (ca-postgres, ca-valkey): first boot runs initdb on the
  volume; every start creates the role/database if missing, sets the password, enables
  pgvector, then writes a readiness marker file (/run/ca-ready).
- pgvector: a Postgres extension that stores embeddings (vectors) and finds the nearest ones
  (`<->`), used by AI apps; enabled in every app database.
- Valkey: the BSD-licensed fork of Redis; append-only file (AOF) on the volume for
  durability, a password, and a memory limit with no eviction.
- Encryption at rest for secrets: AES-256-GCM (ring) with a random nonce per value and the
  scope/name as associated data, so a ciphertext cannot be moved to another secret.
- Readiness via marker file: the guest agent's /ready?check=file: (limited to /run/) plus a
  TCP check from the host decide when a database is ready.
- Shared mode (CA_SERVICES_MODE=shared): a separate role and database per project on one
  shared Postgres server, the Phase 1 way.

Testing
- Unit tests per crate plus control-plane tests against a fake host agent (simulates builds,
  boots, health results, volumes, durable VMs, missing images and failures) and a scratch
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
Not built yet (next phases)
------------------------------------------------------------------

- Phase 2, round 2: MySQL, FerretDB (MongoDB apps), backups and restore, app volumes,
  resizing.
- Phase 3: source upload, no-op redeploys, plan file, rollback, env vars, edge proxy,
  custom domains.
- Phase 4: OpenAPI, remote MCP, A2A.   Phase 5: jailer, vsock, exec.
- Phase 6: accounts, OAuth, cron jobs, storage, more languages, recipes.
- Phase 7: sleep, multiple hosts, regions, CDN.   Phase 8: billing, plans, abuse controls.
