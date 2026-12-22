# Plan: Building an "agent cloud" like ample.computer on top of Firecracker

Goal: a platform where a user tells their AI agent (Claude, ChatGPT, Cursor, Codex) "deploy this",
and the platform reads the repo, provisions compute + the right databases (SQL / NoSQL / cache),
object storage, a URL with TLS, auth (OAuth/OIDC) and email, then keeps the app running.

Where you are today (from these notes): you can boot one Firecracker microVM by hand through the
API socket, give it a tap network (172.16.0.1 <-> 172.16.0.2) with NAT, and deploy an app into it
over SSH. That is the very bottom layer of the product. Everything below is about turning that
into an automated, multi-tenant, safe platform.

---------------------------------------------------------------------------------------------------

## 1. The core idea in one picture

```
 User's AI agent (Claude / ChatGPT / Cursor)          <- the LLM lives HERE, not in your platform
        |
        |  MCP tools: analyze, deploy, logs, env, db, domain, email, rollback
        v
 +------------------ CONTROL PLANE (your SaaS) --------------------------------------+
 |  API server  |  MCP server  |  Auth (OAuth/OIDC)  |  Billing  |  Dashboard        |
 |  Repo analyzer (deterministic)  ->  Deployment manifest (yaml)                     |
 |  Job queue  ->  Build service  ->  Scheduler (picks a host)                        |
 |  Metadata DB (Postgres)                                                            |
 +------------------------------------------------------------------------------------+
        |                                   |                         |
        v                                   v                         v
 +-- HOST (bare metal + KVM) --+   +-- Managed data services --+  +-- Edge --------------+
 | host agent (Rust)           |   | Postgres / MySQL          |  | reverse proxy + TLS   |
 | Firecracker + jailer        |   | Valkey (Redis-compatible) |  | *.yourapp.dev         |
 | tap/bridge networking       |   | Mongo-compatible          |  | custom domains        |
 | rootfs images, snapshots    |   | S3-compatible storage     |  | wakes sleeping VMs    |
 +-----------------------------+   +---------------------------+  +-----------------------+
                                          |
                                   Email service (via SES/Postmark first), Auth service for apps
```

Key principle (same as Ample): the LLM is the *operator*, your platform is the *engine*.
Every action is a deterministic API call. You never let an LLM touch iptables or server uptime.

---------------------------------------------------------------------------------------------------

## 2. Components you have to build (and what to reuse)

### 2.1 Host agent (the thing that runs on each server)
- A daemon written in Rust (the same language as Firecracker) that exposes a small internal API:
  create VM, start, stop, snapshot, restore, delete, stream logs, report capacity.
- Talk to the Firecracker API over its Unix socket with `hyper` + `hyperlocal`. Community crates
  such as `firepilot` / `rustcracker` exist but are less mature than Go's `firecracker-go-sdk`,
  so a thin client of your own is usually simplest.
- `tokio-vsock` for the guest-agent channel; `rtnetlink` + the `nftables` crate for tap/IP/firewall setup.
- Per VM it must: allocate an IP + tap device (or a bridge), set CPU/RAM limits, attach rootfs +
  a data disk, run Firecracker under the **jailer** (chroot + cgroups + seccomp), and clean up.
- Replaces your manual curl scripts in `Scripts/FireCracker_API_Start.txt`.
- Getting code into the VM: instead of SSH, build the app INTO the rootfs before boot, and use
  **vsock** for a small in-guest agent (health checks, logs, env vars, exec for debugging).
- Fast starts: keep one shared read-only base image + a small per-VM writable overlay; use
  Firecracker **snapshots** to restore warm VMs in milliseconds (needed for scale-to-zero).
- Prior art to read: Fly.io's blog posts on Firecracker, `firecracker-containerd`, `flintlock`,
  `ignite` (archived but educational), E2B and CodeSandbox write-ups.

### 2.2 Build service (repo -> bootable VM image)
1. Receive code (git URL, GitHub app, or a tarball uploaded by the agent through MCP).
2. Detect the stack and build an OCI image with **Railpack / Nixpacks** or Cloud Native Buildpacks
   (or use the repo's Dockerfile if one exists).
3. Convert the image to an ext4 rootfs (export the image filesystem, `mkfs.ext4 -d`, the same
   trick as your `rootFsAndKernel.txt`), add your init + guest agent.
4. Cache layers aggressively, builds are the slowest part of "live URL in seconds".
- Run builds inside Firecracker VMs too, user code is untrusted even at build time.

### 2.3 Repo analyzer ("works out what infrastructure it needs")
Do this **deterministically** first; let the user's agent fill gaps through MCP.
- Node: `package.json` deps -> `pg`, `prisma`, `drizzle-orm` => Postgres; `mysql2` => MySQL;
  `mongoose`/`mongodb` => Mongo; `ioredis`/`redis`/`bullmq` => Redis; `@aws-sdk/client-s3` => storage;
  `nodemailer`/`resend` => email; `next-auth`/`better-auth` => auth.
- Python: `requirements.txt`/`pyproject.toml` -> `psycopg`, `sqlalchemy`, `pymongo`, `redis`, `boto3`, `celery`.
- `prisma/schema.prisma` `provider = ...`, `docker-compose.yml` services, `.env.example` keys
  (`DATABASE_URL`, `MONGODB_URI`, `REDIS_URL`, `SMTP_*`) are the strongest signals.
- Output a manifest the user can see and edit, e.g.:

```yaml
app: my-saas
runtime: node20
build: railpack
start: npm run start
port: 3000
services:
  postgres: { version: 16, size: small }
  redis:    { size: small }
  storage:  { bucket: uploads }
  email:    { from: "noreply@my-saas.yourapp.dev" }
  auth:     { providers: [google, github, email-link] }
env_from_services: true   # injects DATABASE_URL, REDIS_URL, S3_*, EMAIL_API_KEY, AUTH_ISSUER ...
```

### 2.4 Managed databases (SQL + NoSQL "according to the repo's needs")
Order of importance for vibe-coded apps: **Postgres >> Redis-compatible > Mongo-compatible > MySQL**.
- Two hosting models:
  - *Shared cluster* (cheap, start here for free tier): one big Postgres, each project gets its own
    database + role + connection limits (PgBouncer in front).
  - *Dedicated microVM per database* (paid tier): a Firecracker VM with a persistent block volume.
- Backups from day one: WAL-G or pgBackRest to object storage, point-in-time restore.
- **Licensing traps (check before you build on them):**
  - MongoDB is SSPL, you can't legally offer it as a service without a commercial deal.
    Use **FerretDB** (Mongo wire protocol on top of Postgres) instead.
  - Redis changed licenses in 2024 (later AGPL for Redis 8). **Valkey** (BSD) is the safe choice.
  - MinIO's community edition has had big licensing/distribution changes; evaluate **Garage**,
    **SeaweedFS**, Ceph RGW, or simply resell Cloudflare R2 / Backblaze B2 at the start.
    *(Decided: Garage, self-hosted, one storage VM per host with a private bucket per project. Built in
    Phase 2, round 3; see `Notes/Phase_Based_Plan.md`. It is AGPL, so we run it unmodified.)*

### 2.5 Networking and edge
- Per-tenant isolation: each VM on its own tap, nftables rules so VMs can't reach each other or
  your control plane, egress rate limits (to stop spam/scanning from user apps).
- Edge proxy: **Caddy** (on-demand TLS with Let's Encrypt) or Traefik/Envoy. Routes
  `appname.yourapp.dev` -> the VM's internal IP; custom domains via CNAME + automatic certs.
- The proxy also holds requests while a sleeping VM is restored from snapshot (scale-to-zero).
- Later: CDN in front (Cloudflare or Bunny) for static assets.

### 2.6 Your own OAuth system (two different things, don't mix them up)
1. **Platform auth**: how *your* users and their AI agents log in to your platform.
   - Remote MCP servers are expected to use **OAuth 2.1** (authorization code + PKCE, dynamic
     client registration) — Claude and ChatGPT connectors will go through this flow. So you need
     a proper authorization server anyway.
2. **Auth-as-a-service for deployed apps** (like Supabase Auth / Clerk): each project gets an OIDC
   issuer, "Sign in with Google/GitHub", email magic links, sessions; injected as env vars.
- Don't write crypto/token code from scratch. Build on **Zitadel, Ory (Kratos + Hydra), Keycloak**
  or a library like Better Auth. Zitadel/Ory are multi-tenant friendly, which you need.

### 2.7 Email system
- Phase 1: send through **Amazon SES / Postmark / Resend** behind your own API. Because you control
  DNS for `*.yourapp.dev` and custom domains, you can auto-create SPF, DKIM and DMARC records.
- Phase 2 (only with real volume): your own MTA (KumoMTA, Postfix, Haraka) on dedicated, warmed IPs.
- Running your own outbound mail on day one is a trap: new IPs land in spam, and one abusive
  free-tier user can get your whole platform blocklisted. Per-tenant quotas, bounce/complaint
  tracking and suspension are mandatory.

### 2.8 MCP server + CLI (the product surface)
Tools to expose (keep them coarse and safe):
`analyze_project`, `deploy`, `get_deployment_status`, `get_logs`, `set_env`, `provision_service`,
`run_db_migration`, `add_domain`, `rollback`, `send_test_email`, `get_usage`.
- Use the official Rust MCP SDK (`rmcp`). Ship: remote MCP (for Claude/ChatGPT connectors),
  a local stdio MCP + CLI (for Cursor, Claude Code, Codex).
- Return **structured, actionable errors** ("build failed at step X, log excerpt, likely fix") —
  the agent's debugging loop ("fix the crash") is only as good as your logs.

### 2.9 Operations
- Metrics: Prometheus + Grafana. Logs: Vector -> Loki/ClickHouse. Uptime checks per app.
- Billing: Stripe (usage-based: VM-hours, GB storage, emails). Quotas enforced by the scheduler.
- Abuse: card or phone verification before always-on apps, crypto-mining detection (CPU patterns),
  phishing scans on new domains, a clear Acceptable Use Policy.

---------------------------------------------------------------------------------------------------

## 3. Recommended tech stack (solo / small team)

| Layer | Choice |
|---|---|
| Control plane, host agent, scheduler | Rust (`tokio`, `axum`, `sqlx`, `serde`, `tracing`) |
| Metadata DB + job queue | Postgres (a simple `SKIP LOCKED` queue, or `apalis`) |
| VMs | Firecracker + jailer, Rust vsock guest agent (small static binary) |
| Builds | Railpack/Nixpacks or Buildpacks -> OCI -> ext4 |
| Edge | Caddy with on-demand TLS |
| DBs | Postgres + PgBouncer, Valkey, FerretDB, MySQL later |
| Object storage | Garage, self-hosted (built); R2/B2 stay an option for larger scale |
| Auth | Zitadel or Ory |
| Email | SES/Postmark behind your API |
| MCP | official Rust MCP SDK (`rmcp`), remote + stdio |
| Dashboard | Next.js |
| Servers | Bare-metal with KVM (Hetzner/OVH dedicated, Latitude.sh). Normal cloud VMs usually don't allow nested KVM; on AWS you'd need `.metal` instances. |

**Why Rust (and what it costs):**
- Pros: Firecracker is written in Rust (rust-vmm crates), so you can read and patch its source;
  no garbage-collector pauses; tiny static binaries for the in-VM agent; memory safety for code
  that handles untrusted tenants.
- Cons: slower iteration at first (borrow checker, async), longer compile times, and a smaller
  Firecracker/containerd tooling ecosystem than Go.
- Rule: use Rust everywhere (one language for a small team), keep the control plane simple, and
  spend the extra rigour on the host agent and guest agent.

---------------------------------------------------------------------------------------------------

## 4. Phased roadmap (rough, for 1–2 people working seriously)

### Phase 0 — Firecracker mastery (weeks 1–2)
- [ ] Turn your manual curl scripts into one script, then into a small Rust program (`tokio` + `hyperlocal`).
- [ ] Run Firecracker through the **jailer**.
- [ ] Boot **10 VMs at once**, each with its own tap, IP and MAC; automatic cleanup.
- [ ] Snapshot a running VM and restore it; measure restore time.
- [ ] Guest agent over vsock (replace SSH).
- Milestone: `./fcctl create --image app.ext4 --mem 512` returns an IP in < 1 s.

### Phase 1 — Deploy a real app from a zip (weeks 3–6)
- [ ] Build pipeline: tarball -> Railpack -> OCI -> ext4 rootfs.
- [ ] Host agent API + Postgres metadata DB.
- [ ] Caddy edge: `myapp.yourapp.dev` with TLS, routed into the VM.
- Milestone: upload a Next.js or FastAPI project, get a public HTTPS URL.

### Phase 2 — Databases and storage (weeks 7–10)
- [ ] Repo analyzer + manifest.
- [ ] Shared Postgres cluster with per-project DB/role, env injection, nightly + WAL backups.
- [x] Valkey, then FerretDB; S3-compatible bucket per project (built and checked).
- [x] VMs that keep running when the host agent restarts, systemd services, kill switch (round 4; built,
  manual checks to be run).
- [ ] Several apps per project that call each other (round 5 in `Notes/Phase_Based_Plan.md`).
- Milestone: a Prisma + Postgres + Redis app deploys with zero manual config.

### Phase 3 — Agent interface (weeks 11–14)
- [ ] Remote MCP server with OAuth 2.1 (your platform auth server).
- [ ] CLI + local MCP; structured logs and errors for the agent.
- [ ] Test the full loop in Claude, ChatGPT, Cursor: "deploy this" -> live URL; "fix the crash" -> logs -> redeploy.
- Milestone: a 60-second demo video of a non-technical person deploying from a chat. **This video is your pitch.**

### Phase 4 — Auth + email as services (weeks 15–18)
- [ ] Per-project OIDC issuer (Google/GitHub/magic link) injected into apps.
- [ ] Email API via SES/Postmark, automatic DKIM/SPF/DMARC, quotas, bounce handling.
- [ ] Custom domains.

### Phase 5 — Make it a business (weeks 19–24)
- [ ] Dashboard, Stripe billing, free tier limits, abuse controls.
- [ ] Monitoring/alerts, status page, ToS + AUP + privacy policy.
- [ ] Private alpha with 20–50 users; then public beta.

### Later
Multi-host scheduler, autoscaling, scale-to-zero, multiple regions, payments for end users
(Stripe Connect), SMS, analytics — Ample's own "next" list.

---------------------------------------------------------------------------------------------------

## 5. Startup strategy (be honest with yourself here)

**Competition is heavy and funded:** Ample itself (ex-Shopify infra leads), Vercel, Netlify,
Railway, Render, Fly.io (which also runs on Firecracker), Replit, Supabase, Lovable Cloud,
Cloudflare. You win by being narrower, not by being "all of it" on day one.

Pick a wedge, for example:
- A **region or market** the big players underprice or serve badly (local data residency, local
  currency payments, lower prices, local-language support).
- An **audience**: students, hackathons, agencies shipping many small client apps, internal tools.
- A **framework**: "best place to deploy X" (e.g. Python/FastAPI + Postgres apps made by agents).
- **Agent-native features** others lack: preview environment per agent change, one-click rollback
  the agent can call, database branching for safe migrations.

**Validate before building everything:**
1. Week 1–2: talk to 20 people who vibe-code (Discords, X, Reddit, college clubs). Ask where
   deployment hurt last time. Don't pitch, listen.
2. Ship the Phase 1 demo even if it's held together with tape; post it (Show HN, X, Reddit, Product Hunt later).
3. Get listed in MCP directories and the Claude / ChatGPT connector catalogs once the remote MCP works.

**Money:**
- Cost: one bare-metal server (~$50–150/month) can host hundreds of small microVMs; that's your
  whole infra bill for alpha.
- Pricing idea: free hobby tier that sleeps when idle, ~$5–20/month for always-on + DB, usage on top.
- Funding: apply to Y Combinator (Ample is the kind of company they fund), or local accelerators;
  a working demo + a few active users matters far more than the deck.

**Legal / safety basics:** company registration, ToS, Acceptable Use Policy, DMCA/abuse contact,
privacy policy (GDPR and your country's data-protection law), and an abuse process for phishing,
spam and crypto mining. Hosting platforms get abused within days of launching a free tier.

---------------------------------------------------------------------------------------------------

## 6. Suggested repo layout

```
agent-cloud/          # Cargo workspace
  Cargo.toml          # [workspace] members = ["crates/*", "guest"]
  crates/
    api/          # control-plane HTTP API (axum)
    hostagent/    # runs on each bare-metal server, drives Firecracker
    builder/      # build workers
    mcp/          # MCP server (rmcp)
    cli/
    firecracker/  # library: API-socket client, VM lifecycle, jailer, snapshots
    network/      # library: tap/bridge, IP allocation, nftables
    analyzer/     # library: repo -> manifest
    services/     # library: postgres, valkey, ferretdb, storage, email, auth provisioners
    scheduler/
  guest/          # init + vsock agent baked into every rootfs (static musl binary)
  images/         # base kernel + rootfs build scripts
  dashboard/      # Next.js
  deploy/         # how you install your own platform (Ansible/Nix)
```

---------------------------------------------------------------------------------------------------

## 7. What to do this week
1. Merge `Scripts/rootFsAndKernel.txt` + `Scripts/FireCracker_API_Start.txt` into one script
   that takes `VM_ID` as an argument and derives tap name, IP and MAC from it.
2. Boot 3 VMs at once with that script and curl an app inside each.
3. Read the Firecracker `jailer` and `snapshot` docs and add both.
4. Write down your wedge (section 5) in one sentence and talk to 5 potential users.
