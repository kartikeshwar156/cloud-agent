# Phase 1 (Foundations): how to check it works

Phase 1 changed the control plane (`ca-api`) in three ways:

1. **State is in Postgres.** Projects, the full deployment history, service status and jobs
   survive a restart. Tables are created automatically on start (`crates/api/migrations/`).
2. **Deploys are background jobs.** `POST /projects/{name}/deploy` returns at once (`202`, status
   `queued`); a worker moves it `queued → provisioning → booting → running` (or `failed`, with
   the error). A crash mid-deploy is recovered on the next start.
3. **Reconciliation.** On start and every 30 s, the control plane compares the database with what
   the host agent really runs: lost VMs mark their deployment `failed`, and leftover VMs of ours
   are removed. VMs it did not create are never touched.

There are also new routes, commands and tools:

- `GET /projects/{name}/deployments`, `GET /projects/{name}/deployments/{id}` and
  `POST /admin/reconcile`.
- CLI: `ca deployments <name> [--id ID]`. `ca deploy` now waits for the result; `--no-wait`
  returns as soon as the deploy is queued.
- MCP: the `deploy` tool waits for the result, and there is a new `list_deployments` tool.

Each check below says what to run, what you should see, and what it proves. Work through them in
order, because later checks reuse the `hello` project.

---

## 0. One-time setup

```bash
cd ~/Desktop/cloud-agent
sudo apt install postgresql            # skip if already installed

# A role and database for the control plane's own state.
# CREATEDB lets the automated tests make throwaway databases with the same role.
sudo -u postgres psql -c "CREATE ROLE cloud_agent LOGIN PASSWORD 'devpassword' CREATEDB;"
sudo -u postgres psql -c "CREATE DATABASE cloud_agent OWNER cloud_agent;"

export CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent
alias ca="$PWD/target/debug/ca"
alias db="psql $CA_DATABASE_URL"
```

Put the `export` and both `alias` lines in every terminal you use below.

---

## 1. Build and run the automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent cargo test
```

**Expect:** every `test result:` line says `ok`, and nothing prints `SKIPPED`. These suites matter:

| Suite | Tests | Covers |
|---|---|---|
| `api` → `tests/control_plane.rs` | 6 | the full API against a fake host agent and a real Postgres: background deploy, redeploy, history, stop, delete, failed boot, restart, crash recovery, reconcile, request validation |
| `analyzer` → `tests/fixtures.rs` | 9 | Node/Express, Next.js + Prisma, FastAPI, Flask + compose, Django, static, Dockerfile, empty dir |
| `network`, `scheduler` | 2 + 2 | IP/MAC/tap plan for all 254 VMs, host picking |

Each control-plane test creates its own database named `ca_test_*`. To remove them afterwards:

```bash
psql $CA_DATABASE_URL -Atc "SELECT 'DROP DATABASE ' || datname || ';' FROM pg_database WHERE datname LIKE 'ca_test_%'" | psql $CA_DATABASE_URL
```

---

## 2. Start everything

```bash
# terminal 1 (root, real Firecracker)
./scripts/dev-hostagent.sh

# terminal 2
./scripts/dev-api.sh
```

**Expect** in terminal 2:

```
INFO api: startup reconcile report=Report { lost: [], removed: [], unknown: [], unreachable_hosts: [] }
INFO ca_api: control plane listening on http://127.0.0.1:8080
```

**Also check** that `./scripts/dev-api.sh` *without* `CA_DATABASE_URL` refuses to start and says
why.

**Tables exist:**

```bash
db -c '\dt'
```

**Expect:** `deployments`, `hosts`, `jobs`, `projects`, `service_instances`, `users` and
`_sqlx_migrations`.

---

## 3. A deploy runs in the background

```bash
ca create hello examples/hello-python
ca deploy hello --no-wait
```

**Expect:** it returns immediately with `"status": "queued"` and an `"id"` like
`hello-1765720000123`.

```bash
ca deployments hello          # run it a few times
```

**Expect:** the status moves through `provisioning` / `booting` to `running`, and `internal_url`
and `vm` are filled in.

Now the waiting form:

```bash
ca deploy hello
```

**Expect:** progress lines on stderr (`hello-…: queued`, `…: booting`, `…: running`), then the
deployment JSON with `"status": "running"`.

```bash
curl http://172.16.N.2:8000   # use internal_url from the output
```

**Expect:** the app answers. **Proves:** deploys go through the job queue and workers.

---

## 4. History, and only one VM per project

After the two deploys in check 3:

```bash
ca deployments hello
curl -s localhost:7070/vms | python3 -m json.tool | grep '"id"'
```

**Expect:**

- The history (newest first) is `running`, `stopped`.
- The host agent has exactly **one** VM, and its id is the `running` deployment's id.

```bash
ca deployments hello --id <the stopped id>
```

**Expect:** the old deployment, with its `vm`, `services` and timestamps kept.

---

## 5. State survives a restart

1. Press Ctrl-C in terminal 2, then run `./scripts/dev-api.sh` again.
2. Run:

   ```bash
   ca status hello
   ca deployments hello
   curl http://172.16.N.2:8000
   ```

**Expect:**

- `deployment` is the same id with status `running`, and the history is unchanged.
- The app still answers. A restart of the control plane does not touch running VMs.

**Before Phase 1,** this showed `project hello not found`.

---

## 6. Crash in the middle of a deploy is recovered

```bash
ca deploy hello --no-wait
ca deployments hello | head -5     # status should be provisioning or booting
pkill -9 ca-api                    # simulate a crash (do this within ~1 s)
db -c "select id, state, attempts from jobs order by id desc limit 1"   # state = running
./scripts/dev-api.sh               # terminal 2 again
```

If the status had already reached `running` before the kill, deploy again and kill sooner.

**Expect:**

- The startup log shows `WARN api: re-queued jobs interrupted by the last shutdown jobs=1`, then
  `job started … attempt=2` and `job done`.
- `ca deployments hello` shows that deployment `running`.
- `curl -s localhost:7070/vms` shows **one** VM for `hello`, with no duplicate or half-made VM.
  The retry deletes any VM the crashed attempt left behind before booting again.

---

## 7. A lost VM is noticed (reconcile)

Delete the running VM behind the control plane's back:

```bash
ID=$(ca status hello | grep -m1 '"id": "hello-' | cut -d'"' -f4); echo $ID
curl -s -X DELETE localhost:7070/vms/$ID
curl -s -X POST localhost:8080/admin/reconcile     # or wait up to 30 s
```

**Expect:**

- The report shows `"lost": ["<ID>"]`.
- `ca deployments hello --id $ID` shows `"status": "failed"` with
  `"error": "VM is no longer on host local"`.
- `ca status hello` shows `"deployment": null`.

The same happens for every app if you restart the host agent, because it stops all VMs on exit.
Try it: Ctrl-C terminal 1, start it again, then reconcile.

---

## 8. VMs the control plane did not make are left alone

```bash
curl -s -X POST localhost:7070/vms -H 'content-type: application/json' -d '{"id":"test-1"}'
curl -s -X POST localhost:8080/admin/reconcile
curl -s localhost:7070/vms | grep -c '"test-1"'     # still 1
curl -s -X DELETE localhost:7070/vms/test-1         # clean up
```

**Expect:** the report shows `"unknown": ["test-1"]`, and the VM still exists afterwards.

---

## 9. A failed deploy records why

Stop the host agent (Ctrl-C in terminal 1), then:

```bash
ca deploy hello
```

**Expect:**

- The command exits with an error.
- The deployment has `"status": "failed"` and an `"error"` like
  `calling the host agent at http://127.0.0.1:7070: … Connection refused`.
- `db -c "select id, state, last_error from jobs order by id desc limit 1"` shows the job as
  `failed` with the same error.

Start the host agent again afterwards.

---

## 10. A newer deploy cancels one that has not started

1. Restart the API with no workers, so jobs stay queued:

   ```bash
   CA_DEPLOY_WORKERS=0 ./scripts/dev-api.sh       # terminal 2
   ```

2. Queue two deploys:

   ```bash
   ca deploy hello --no-wait
   ca deploy hello --no-wait
   ca deployments hello | grep '"status"' | head -2
   ```

   **Expect:** the newest is `queued` and the one before it is `cancelled`.

3. Restart the API normally (`./scripts/dev-api.sh`).

   **Expect:** the queued deploy runs to `running` on its own.

---

## 11. Stop and delete

```bash
ca stop hello
ca deployments hello | head -5
curl -s localhost:7070/vms
```

**Expect:**

- The last deployment is `stopped`.
- The host agent has no `hello` VM.
- `ca logs hello` says the project is stopped.

```bash
curl -s -X DELETE localhost:8080/projects/hello -w '%{http_code}\n'
db -c "select count(*) from deployments"
```

**Expect:** `204`, and `0` deployments left (the history is deleted with the project).

---

## 12. MCP (Claude Code)

```bash
claude mcp add cloud-agent -e CA_API_URL=http://127.0.0.1:8080 -- ~/Desktop/cloud-agent/target/debug/ca-mcp
```

In Claude Code, ask: *"create a project hello from ~/Desktop/cloud-agent/examples/hello-python on
cloud-agent and deploy it, then show its deployment history"*.

**Expect:**

- The `deploy` tool returns only after the deployment is `running` (or `failed`, with the error).
- `list_deployments` shows the history.

---

## Pass/fail checklist

| # | Check | Pass? |
|---|---|---|
| 1 | All automated tests pass, none SKIPPED | |
| 2 | API refuses to start without `CA_DATABASE_URL`; tables created | |
| 3 | `--no-wait` returns `queued`; deploy reaches `running`; app answers | |
| 4 | History is `running`, `stopped`; one VM on the host | |
| 5 | Restart of `ca-api` keeps projects and deployments; app keeps running | |
| 6 | `kill -9` mid-deploy: job re-queued, ends `running`, no duplicate VM | |
| 7 | Deleted VM → deployment `failed`, project has no deployment | |
| 8 | Hand-made VM reported as `unknown`, not deleted | |
| 9 | Host agent down → deployment `failed` with the error; job `failed` | |
| 10 | Newer deploy cancels the queued one | |
| 11 | Stop removes the VM; delete removes the project and its history | |
| 12 | MCP `deploy` waits for the result; `list_deployments` works | |

## Known limits (planned for later steps)

- **Redeploys still have a short outage.** The old VM is stopped before the new one boots, and if
  the new one fails the app stays down. Zero-downtime switching and automatic rollback are
  Steps 6–7.
- **`running` means the VM booted, not that the app is healthy.** A bad start command still
  shows `running`; check `ca logs`. Health checks are Step 6.
- **Crash recovery assumes one `ca-api` process.** On start it re-queues *every* job marked
  running. Several processes would need a lease timeout.
- **The project source is still a path on the host.** Upload is Step 4.
