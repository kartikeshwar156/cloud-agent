cloud-agent: features built so far
==================================

Updated after every phase. Each section lists what that phase added; together they describe
what cloud-agent can do today. Full plan: Notes/Phase_Based_Plan.md. Manual checks for each
phase: phase_Tests/.

Last updated: Phase 1.5 (branch phase-1.5-build-and-health)


## In the code today (summary)

Languages and images
- Node, TypeScript, Python and static sites.
- Runtime images python312 (Python 3.12) and node22 (Node 22).

Deploying
- Analyze a repo: runtime, start command, port, build command, which services it needs.
- Create a project, deploy it, stop it.
- Build in a throwaway build VM (pip / npm install, npm run build); --build, --no-build.
- Web apps (with a port) and workers (no port, --kind worker).
- Health check before "running"; the old version keeps serving until the new one is healthy.
- Deployment history with statuses: queued, provisioning, building, booting, running,
  failed, stopped, cancelled.

Logs and errors
- Build, runtime and deploy logs, also for older deployments.
- Error codes with hints; --format json; exit codes 0 live / 1 failed / 2 needs input.

Databases
- Postgres per project on a shared Postgres server (own role, database, DATABASE_URL).

Infrastructure
- Firecracker microVMs, one per deployment.
- One network per VM, NAT to the internet, VMs isolated from each other.
- Host agent (root, :7070): VMs, builds, health probes.
- Control plane (ca-api, :8080): state in Postgres, deploy job queue, crash recovery,
  reconcile every 30 s.
- Guest agent inside each VM: /health, /ready.

Interfaces
- CLI `ca`: analyze, create, deploy, deployments, status, logs, stop, projects.
- MCP server (stdio), 8 tools, so Claude Code can deploy.
- Optional shared API token.

Not yet: a database VM per app, uploads, domains/TLS, accounts, billing (see the end of
this file).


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

Networking
- TAP devices: a virtual network cable per VM (fc-tapN), one end in the VM, one on the host.
- Small subnets (/30 per VM): VM N gets 172.16.N.2, the host side 172.16.N.1; the IP is
  derived from the VM's MAC address, so no DHCP is needed.
- NAT (iptables MASQUERADE) and IP forwarding: VM traffic leaves through the host's network
  under the host's IP, which is how builds download packages.
- Firewall rules (iptables FORWARD): VM-to-VM traffic is dropped; only replies to
  connections a VM started come back in (connection tracking, RELATED,ESTABLISHED).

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
  (tokio watch channel) instead of starting a second one.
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
- Postgres per project on a shared server: a separate role and database per project, the
  connection string given to the app as DATABASE_URL.

Testing
- Unit tests per crate plus control-plane tests against a fake host agent (simulates builds,
  boots, health results and failures) and a scratch Postgres database.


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
Not built yet (next phases)
------------------------------------------------------------------

- Phase 2: a database per app, each in its own microVM (Postgres+pgvector, Valkey, MySQL,
  FerretDB), with persistent volumes, app-to-database firewall, secrets, backups.
- Phase 3: source upload, no-op redeploys, plan file, rollback, env vars, edge proxy,
  custom domains.
- Phase 4: OpenAPI, remote MCP, A2A.   Phase 5: jailer, vsock, exec.
- Phase 6: accounts, OAuth, cron jobs, storage, more languages, recipes.
- Phase 7: sleep, multiple hosts, regions, CDN.   Phase 8: billing, plans, abuse controls.
