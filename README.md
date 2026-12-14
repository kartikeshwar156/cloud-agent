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
                         │      │ services → Postgres db/role, env vars
                         │      │ scheduler → pick host
                         │      ▼
                         │   ca-hostagent  (root, :7070, one per server)
                         │      │ network  → fc-tapN, 172.16.N.0/30, NAT, isolation
                         │      │ builder  → copy rootfs, bake /app + env + systemd units
                         │      │ firecracker → API socket: machine-config, boot, drive, net, start
                         │      ▼
                         └─► microVM: systemd → ca-net, ca-app (your app), ca-guest (:9000)
```

## What works and what is stubbed

| Piece | Crate | Status |
|---|---|---|
| Firecracker API client, boot, pause/resume, snapshot | `crates/firecracker` | working (not yet under `jailer`) |
| Tap devices, IP plan, NAT, VM-to-VM isolation | `crates/network` | working (shells out to `ip`/`iptables`) |
| Repo analyzer: runtime, start cmd, port, SQL/NoSQL/cache/storage/email/auth needs | `crates/analyzer` | working for Node and Python |
| Bake app + env + systemd units into a per-VM rootfs | `crates/builder` | working (no dependency install yet) |
| Host agent HTTP API | `crates/hostagent` | working |
| Control plane: projects, deploy history, logs, stop | `crates/api` | working, state in Postgres |
| Background deploy jobs (`SKIP LOCKED` queue), crash recovery, reconcile with host agents | `crates/api` | working |
| Postgres per project (role + database + `DATABASE_URL`) | `crates/services` | working against a shared Postgres |
| Valkey, FerretDB (Mongo), MySQL, S3 storage, email, app auth | `crates/services` | stubs with a written plan in each file |
| Platform OAuth 2.1 (needed for remote MCP connectors) | `crates/api/src/auth.rs` | shared bearer token for now |
| MCP server (stdio) | `crates/mcp` | working, 8 tools |
| CLI `ca` | `crates/cli` | working |
| Guest agent `/health` | `guest` | working (TCP; vsock is the next step) |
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

Optional: build the in-VM guest agent as a static binary. The host agent installs it in every VM
when the file exists.

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release -p guest --target x86_64-unknown-linux-musl
```

### 2. Run the host agent (terminal 1, needs sudo)

```bash
./scripts/dev-hostagent.sh
```

It uses `~/Desktop/FireCracker_Learning/{firecracker, vmlinux-*, *.ext4}` (override with
`FC_DIR=...`). Your `ubuntu-24.04.ext4` is only ever copied, never changed. On start it enables IP
forwarding and adds iptables rules for NAT and for blocking VM-to-VM traffic, the same things your
manual script did. Ctrl-C stops all VMs and removes their tap devices.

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
ca analyze examples/hello-python     # Python, "python3 app.py", port 8000, needs postgres
ca create hello examples/hello-python
ca deploy hello                      # queues, waits, prints the deployment (status running + internal_url)
ca deployments hello                 # deployment history
curl http://172.16.1.2:8000          # use the internal_url from the deploy output
ca logs hello
ca stop hello
```

The example needs `python3` inside the base rootfs. If it is missing, install it once into
`ubuntu-24.04.ext4`.

The app's own Postgres shows as `pending` until you give the control plane an admin URL for the
shared Postgres:

```bash
sudo -u postgres psql -c "ALTER USER postgres PASSWORD 'devpassword';"
# postgresql.conf: listen_addresses = '*'
# pg_hba.conf:     host all all 172.16.0.0/16 scram-sha-256
sudo systemctl restart postgresql
CA_POSTGRES_ADMIN_URL=postgres://postgres:devpassword@127.0.0.1:5432/postgres ./scripts/dev-api.sh
```

Then `ca deploy hello` again, and the app reports `"database_configured": true`.

### 5. Let Claude Code deploy for you

```bash
claude mcp add cloud-agent -e CA_API_URL=http://127.0.0.1:8080 -- ~/Desktop/cloud-agent/target/debug/ca-mcp
```

Then, in Claude Code: *"deploy ~/Desktop/cloud-agent/examples/hello-python on cloud-agent"*.

## Code graph (Graphify)

`./scripts/setup-graphify.sh` installs [Graphify](https://github.com/Graphify-Labs/graphify),
registers its `/graphify` skill for Claude Code in this repo, builds an offline code-only graph in
`graphify-out/`, and adds git hooks that rebuild the graph on each commit. After that, ask the
graph instead of grepping, for example `graphify query "how does a deploy reach Firecracker?"`.

## Tests

```bash
cargo test                                   # unit + analyzer fixture tests
# control-plane tests need a Postgres role that may CREATE DATABASE:
CA_TEST_DATABASE_URL=postgres://postgres:PASSWORD@127.0.0.1:5432/postgres cargo test -p api
```

## Environment variables

| Variable | Used by | Default |
|---|---|---|
| `CA_FIRECRACKER_BIN`, `CA_KERNEL`, `CA_BASE_ROOTFS` | host agent | required (set by the dev script) |
| `CA_WORK_DIR` | host agent | `/var/lib/cloud-agent/vms` |
| `CA_GUEST_AGENT_BIN` | host agent | unset (skip) |
| `CA_HOSTAGENT_LISTEN` | host agent | `127.0.0.1:7070` |
| `CA_GUEST_NAMESERVER` | host agent | `1.1.1.1` |
| `CA_API_LISTEN` | api | `127.0.0.1:8080` |
| `CA_DATABASE_URL` | api | required (control-plane state) |
| `CA_DEPLOY_WORKERS` | api | `4` |
| `CA_RECONCILE_SECS` | api | `30` |
| `CA_TEST_DATABASE_URL` | `cargo test -p api` | unset (control-plane tests print SKIPPED) |
| `CA_HOSTAGENT_URL` | api, cli | `http://127.0.0.1:7070` |
| `CA_API_TOKEN` | api, cli, mcp | unset (no auth) |
| `CA_POSTGRES_ADMIN_URL`, `CA_POSTGRES_PORT` | api | unset, `5432` |
| `CA_APPS_DOMAIN` | api | unset |
| `CA_API_URL` | cli, mcp | `http://127.0.0.1:8080` |

## Suggested order to finish it

1. Get it compiling and the example deploying end to end.
2. Jailer + cgroups for every VM (`crates/firecracker`). This is the security boundary.
3. Builder installs dependencies (`npm ci`, `pip install`) inside a build VM, plus runtime images (`images/`).
4. Edge proxy: register routes with Caddy's admin API on deploy, so apps get `https://name.domain`.
5. ~~Persist control-plane state in Postgres~~ (done in Phase 1, see `phase_Tests/`).
6. Valkey and FerretDB provisioners, then storage and email (`crates/services/src/*.rs`).
7. OAuth 2.1 + remote MCP transport, so Claude.ai and ChatGPT connectors work.
8. Snapshots for fast starts and scale-to-zero, then multi-host scheduling.
