# Phase 1.5 (Build and Health): how to check it works

Phase 1.5 lets real apps run, and only calls them `running` when they actually work:

1. **Runtime images.** `images/build-runtime.sh` makes `python312.ext4` and `node22.ext4` from your
   Ubuntu base rootfs. Python apps boot from `python312`, Node apps from `node22`.
2. **Build VMs.** If an app has dependencies (`requirements.txt`, `package.json`), a throwaway VM
   boots the runtime image with the app and runs `pip install -r requirements.txt` (into the
   app's own virtualenv, `/app/.venv`) or `npm ci && npm run build`. Its disk becomes the artifact
   the app VM boots from. The new status is `building`.
3. **Health checks.** A deployment is `running` only when its port accepts connections from the
   host (web apps). For workers, the process must stay up for 10 s without a restart. Otherwise
   it is `failed`, with the reason and the last console lines.
4. **The old deployment keeps serving** until the new one is healthy. A broken build or a crashing
   app no longer takes the running app down.
5. **Workers:** `ca deploy NAME --kind worker`. They get no port and no URL.
6. **Logs by kind:**
   - `ca logs NAME --kind build` shows the pip or npm output;
   - `--kind runtime` (the default) shows the VM console;
   - `--kind deploy` shows each pipeline step.
7. **For agents and scripts:**
   - `ca --format json …` prints exactly one JSON document.
   - Exit codes: `0` running, `1` failed, `2` the request needs more input.
   - Every error has a `code` and usually a `hint`.
   - Failed deployments have an `error_code`, such as `build_failed` or `health_check_failed`.

Each check says what to run, what you should see, and what it proves. Work through them in order:
later checks reuse the `api` and `jobs` projects.

---

## 0. Setup

```bash
cd ~/Desktop/cloud-agent
git switch phase-1.5-build-and-health
export CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent
alias ca="$PWD/target/debug/ca"
alias db="psql $CA_DATABASE_URL"
rustup target list --installed | grep musl     # expect x86_64-unknown-linux-musl (already added)
```

Put the `export` and both `alias` lines in every terminal you use below.

**Restart on new code.** The host agent (terminal 1) and the control plane (terminal 2) must both
run the latest code of this branch: Ctrl-C both, then start them as in check 3. Do this again
whenever the branch changes while you test (two fixes were made during testing: VM networking
and the Python virtualenv; see "Fixed during testing" at the end). Nothing is lost: state is in
Postgres, and restarting the host agent only stops VMs (reconcile reports them as `lost`).

---

## 1. Automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=$CA_DATABASE_URL cargo test
```

**Expect:** every `test result:` line says `ok`, and nothing prints `SKIPPED`. New or changed:

| Suite | Tests | Covers |
|---|---|---|
| `api` → `tests/control_plane.rs` | 12 (6 new) | build then boot from the artifact; failed build keeps the old app; health check failure keeps the console; exited VM fails fast; workers and crash-looping workers; missing image; crash during a build; error codes |
| `analyzer` → `tests/fixtures.rs` | 10 | `build_command` (`npm ci`, `npm install && npm run build`, `python3 -m venv .venv && .venv/bin/pip install -r requirements.txt`) and `image` |
| `builder` | 5 | build script records the exit code then reboots; build and app units put `/app/.venv/bin` on `PATH`; the network unit waits for the VM's IP before adding the default route; app copy skips `node_modules`, `.git`, `venv` |
| `hostagent` | 3 | build outcomes (ok, failed, timeout, never ran); guest agent replies |
| `guest` | 2 | `/ready?check=tcp:PORT` |

---

## 2. Build the runtime images (once)

```bash
sudo images/build-runtime.sh python312
sudo images/build-runtime.sh node22
```

Each takes a few minutes and needs internet.

**Expect:**

- Each run ends with `==> done: /var/lib/cloud-agent/images/<name>.ext4 (4.0G apparent, … on disk)`.
- `python312` reports `Python 3.12.x` and `pip 24.x`.
- `node22` reports `node v22.x, npm 10.x`.

```bash
ls -la /var/lib/cloud-agent/images/
/sbin/debugfs -R 'cat /etc/cloud-agent-runtime' /var/lib/cloud-agent/images/python312.ext4
```

**Expect:** both files, and a line like `python312: Python 3.12.3 … (built … from ubuntu-24.04.ext4)`.

**Proves:** runtime images are built from your base image without changing it. Compare its date:
`ls -la ~/Desktop/FireCracker_Learning/*.ext4`.

---

## 3. Start everything

```bash
# terminal 1
./scripts/dev-hostagent.sh

# terminal 2
./scripts/dev-api.sh
```

**Expect** in terminal 1:

- `images: /var/lib/cloud-agent/images (node22.ext4 python312.ext4 )`.
- `guest agent: …/x86_64-unknown-linux-musl/release/ca-guest`, so it is now installed in every VM.
- A log line `runtime images images=["node22", "python312"]`.

**Expect** in terminal 2: the control plane starts. Migration `0002` is applied on start:

```bash
db -Atc "select version from _sqlx_migrations order by version"   # 1 and 2
db -c '\d deployment_logs'
curl -s localhost:7070/health                                      # "images":["node22","python312"]
```

**Note:** restarting the host agent stopped Phase 1's `hello` VM, so the startup reconcile reports it
in `lost`. That is expected.

### 3b. VMs can reach the internet

Builds download packages, so a VM needs a default route and DNS. Boot a plain test VM and look
from inside it:

```bash
curl -s -X DELETE localhost:7070/vms/net-1     # in case an earlier net-1 is left over ("conflict")
curl -s -X POST localhost:7070/vms -H 'content-type: application/json' -d '{"id":"net-1","image":"python312"}'
# use the "guest_ip" it prints, e.g. 172.16.1.2 (a real address; ssh fails on "172.16.N.2")
ssh -i ~/Desktop/FireCracker_Learning/ubuntu-24.04.id_rsa root@172.16.1.2 'ip route; cat /etc/resolv.conf; ping -c1 -W2 1.1.1.1; getent hosts pypi.org'
curl -s -X DELETE localhost:7070/vms/net-1
```

Keep the `ssh` command on one line: it runs the four commands and returns. If you get a prompt
inside the VM instead (`root@ubuntu-fc-uvm:~#`), leave with `exit`, **not** `reboot`: with
Firecracker a reboot ends the VM (its state becomes `exited`, and `ssh` then says
`No route to host`). If `ssh` warns that the host key changed (every new VM has a new one), add
`-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null`.

**Expect:**

- `default via 172.16.1.1 dev eth0` in `ip route`;
- `nameserver 1.1.1.1`;
- the ping gets a reply, and `pypi.org` resolves.

| You see | Cause |
|---|---|
| no `default via` line | the host agent runs old code: restart terminal 1 |
| route present, ping fails | host forwarding or firewall: `sudo iptables -L FORWARD -v -n` (a Docker or ufw `DROP` policy) |
| ping works, `pypi.org` does not resolve | your network blocks 1.1.1.1: restart terminal 1 with `CA_GUEST_NAMESERVER=<your router's DNS>` |

**Proves:** the network unit adds the route only after the VM has its IP, and NAT works.

#### What the command does, and how to read its output

`ssh -i <key> root@<guest_ip> '<commands>'` logs into the VM as root with the base image's key,
runs the quoted commands **inside the VM**, prints their output and disconnects. Everything below
is what the VM sees, not your laptop. A passing run looks like this:

```
default via 172.16.1.1 dev eth0
172.16.1.0/30 dev eth0 proto kernel scope link src 172.16.1.2
nameserver 1.1.1.1
PING 1.1.1.1 (1.1.1.1) 56(84) bytes of data.
64 bytes from 1.1.1.1: icmp_seq=1 ttl=58 time=24.1 ms
...
2a04:4e42:200::223 pypi.org
2a04:4e42:400::223 pypi.org
```

1. **`ip route`**: where the VM sends packets.
   - `default via 172.16.1.1 dev eth0`: anything that isn't local goes to `172.16.1.1`, your
     laptop. This is the line that was missing before the fix; without it the VM can only reach
     the laptop.
   - `172.16.1.0/30 dev eth0 … src 172.16.1.2`: the VM's own small network, with the VM (`.2`)
     and the laptop (`.1`).
2. **`cat /etc/resolv.conf`**: the DNS server the VM asks to turn names into addresses.
   `nameserver 1.1.1.1` is Cloudflare's public DNS, written by `ca-net` at boot
   (`CA_GUEST_NAMESERVER` changes it).
3. **`ping -c1 -W2 1.1.1.1`**: one packet to an internet address, using no names and no DNS. A
   reply (`64 bytes from 1.1.1.1 … time=24.1 ms`) means the packet left the VM, went through the
   laptop and the router, and the answer came back. `ttl=58` means it passed about 6 routers.
   This proves **routing and NAT** work.
4. **`getent hosts pypi.org`**: the lookup pip does before downloading. Getting addresses back
   proves **DNS** works. They are IPv6 because `getent hosts` shows IPv6 answers first. The VM has
   no IPv6 route, but pypi.org also has IPv4 addresses, and pip uses those.

#### How a packet gets from the VM to the internet

```
VM 172.16.1.2 ──eth0──► fc-tap1 (laptop, 172.16.1.1)
   1. route: "default via 172.16.1.1"
                              │ 2. the laptop forwards it (net.ipv4.ip_forward = 1;
                              │    iptables FORWARD: fc-tap+ → wlo1 ACCEPT)
                              ▼
                       NAT (iptables MASQUERADE)
                              │ 3. source 172.16.1.2 is replaced by the laptop's 192.168.0.7
                              ▼
                       wlo1 (Wi-Fi) → router 192.168.0.1 → internet → 1.1.1.1
reply: 1.1.1.1 → router → laptop → NAT maps it back to 172.16.1.2 → fc-tap1 → VM
       (allowed by the FORWARD rule wlo1 → fc-tap+ RELATED,ESTABLISHED)
```

- **The tap device** (`fc-tap1`) is a virtual network cable: one end is the VM's `eth0`, the other
  end is on the laptop. Each VM gets its own tap and its own `/30` network.
- **Forwarding:** the laptop acts as a router for the VM, passing its packets on to the Wi-Fi.
- **NAT:** the router only knows the laptop, so the laptop sends the VM's packets under its own
  address and remembers which VM each reply belongs to. To pypi.org, a build looks like it comes
  from your laptop.
- **Firewall:** VMs may start connections out; only replies come back in; VM-to-VM traffic is
  dropped (`fc-tap+ → fc-tap+ DROP`).

The host agent sets up the NAT and firewall rules when it starts, and the tap device when it
creates each VM. Inside the VM, `ca-net` adds the default route and the DNS server at boot, after
`fcnet` has given `eth0` its address. Your laptop's interface (`wlo1`) and addresses
(`192.168.0.x`) may differ on another machine; check with `ip route` on the host.

---

## 4. FastAPI + psycopg2: build, boot, healthy

```bash
ca create api examples/python-fastapi-postgres
ca deploy api
```

If `ca create` says `error: project api exists`, it was created in an earlier attempt: skip it and
just deploy. Earlier failed attempts stay in `ca deployments api` as `failed`; that is history, not
a problem.

**Expect:**

- Progress on stderr: `queued` → (`provisioning`, often too short to show) → `building` (30–90 s
  while pip runs) → `booting` → `running`.
- Then the deployment JSON, with:
  - `"status": "running"`;
  - `"build": {"ok": true, "exit_code": 0, "command": "python3 -m venv .venv && .venv/bin/pip install -r requirements.txt", "image": "python312", …}`;
  - an `internal_url`.

**While it is building,** in another terminal:

```bash
sudo ls /var/lib/cloud-agent/vms/ /var/lib/cloud-agent/artifacts/
```

**Expect:** a `api-….build` work dir and an `api-….ext4.partial` artifact. When it is `running`,
both are gone: the artifact was moved into the VM's own dir.

**Then:**

```bash
curl http://172.16.N.2:8000          # internal_url from the output
ca logs api --kind build
ca logs api --kind deploy
```

**Expect:**

- `curl` returns `{"message":"Hello from FastAPI …","database":"not configured …"}`.
- The build log is pip's output: it starts with `+ python3 -m venv .venv` and
  `+ .venv/bin/pip install -r requirements.txt`, and ends with
  `Successfully installed … fastapi … psycopg2-binary … uvicorn …`.
- The deployment's `services` list shows postgres with
  `"detail": "shared Postgres not configured (set CA_POSTGRES_ADMIN_URL)"`. That is expected here:
  the database is check 6.
- The deploy log lists these steps:
  - `building on local with image python312: …`
  - `build succeeded in …s`
  - `VM booted on local at …`
  - `healthy after …s`
  - `now serving` (on a first deploy)

**Proves:** dependencies are installed in a build VM, not on the host, and the app starts from the
built artifact. `fastapi` is not in the runtime image, so without the build step the app could not
import it. They go into `/app/.venv`, so the versions in `requirements.txt` win over the older
packages the image's Python got from apt (uvicorn 0.27, pydantic 1.10).

**If it fails:**

| You see | Cause |
|---|---|
| `build_failed`, build log ends with `Temporary failure in name resolution` | the VM has no internet: run check 3b |
| `build_failed`, build log ends with `Cannot uninstall uvicorn 0.27.1 … installed by debian` | the control plane runs old code (its build command has no `venv`): restart terminal 2 |
| the build succeeds, then `health_check_failed` with `ModuleNotFoundError` in the console lines | the host agent runs old code (no `/app/.venv/bin` on `PATH`, so the image's old `uvicorn` starts): restart terminal 1 |

---

## 5. Express + pg on node22

```bash
ca create web examples/node-express-pg
ca deploy web
curl http://172.16.M.2:3000
ca logs web --kind build | tail -5
```

**Expect:**

- `running`, with `build.command` = `npm install` (the example has no lockfile).
- `curl` returns `{"message":"Hello from Express …"}`.
- The build log ends with npm's `added N packages …`.

**Proves:** the Node path works the same way.

---

## 6. (Optional) The drivers really talk to Postgres

Only if you set up the shared Postgres as described in the README (`CA_POSTGRES_ADMIN_URL`, the
`pg_hba.conf` line for `172.16.0.0/16`). Restart `dev-api.sh` with `CA_POSTGRES_ADMIN_URL`, then:

```bash
ca deploy api && curl -s http://172.16.N.2:8000
ca deploy web && curl -s http://172.16.M.2:3000
```

**Expect:** `"database": "PostgreSQL 18.x …"` from both apps.

**Proves:** `psycopg2` and `pg`, installed by the build, connect from inside their microVMs.

---

## 7. A failed build shows the pip error, and the app keeps serving

```bash
OLD_URL=$(ca --format json status api | python3 -c "import json,sys; print(json.load(sys.stdin)['deployment']['internal_url'])")
ca deploy api --build "pip install this-package-does-not-exist-xyz==9.9"; echo "exit=$?"
```

**Expect:**

- `building` → `failed`, then:

  ```
  error: deployment api-… failed (build_failed)
  hint: see the build output: ca logs api --kind build
  exit=1
  ```

- The printed deployment has `"error_code": "build_failed"`, `"build": {"ok": false, "exit_code": 1, …}`
  and `"vm": null`.
- Its `error` ends with pip's own message, like
  `ERROR: No matching distribution found for this-package-does-not-exist-xyz==9.9`.
  (A custom `--build` command runs as written; this one uses the system `pip`, which is fine
  because it is meant to fail.)

```bash
ca logs api --kind build
curl -s $OLD_URL
ca status api | grep -m1 '"status"'
```

**Expect:** the full pip output; the old app still answers; the project's deployment is still the
old one, `running`.

**Before Phase 1.5,** there was no build. Now a failed build changes nothing that is live.

---

## 8. An app that crashes fails its health check

This waits for the health timeout (90 s). To make it shorter, restart terminal 2 with
`CA_HEALTH_TIMEOUT_SECS=30 ./scripts/dev-api.sh`.

```bash
ca deploy api --no-build --start "python3 nope.py"; echo "exit=$?"
```

**Expect:**

- `booting` → `failed`; `exit=1`; `error_code` = `health_check_failed`.
- The error starts `the app did not answer on port 8000 within 90s: nothing answers on 172.16.K.2:8000 yet (…)`.
- Below that are the last console lines, including
  `python3: can't open file '/app/nope.py': [Errno 2] No such file or directory`.
- The old deployment is still `running` and answers (check as in 7).

```bash
ID=$(ca --format json deployments api | python3 -c "import json,sys; print(json.load(sys.stdin)[0]['id'])")
ca logs api --deployment $ID | tail -5
```

**Expect:** the failed VM's live console (`"source": "live"` with `--format json`). Reconcile keeps
the newest failed VM for its logs.

---

## 9. Listening on 127.0.0.1 is caught, with a hint

```bash
ca deploy api --start "uvicorn main:app --host 127.0.0.1 --port 8000"
```

This builds again, then waits for the health timeout.

**Expect:** `health_check_failed`, and the error says:

```
the app listens on port 8000 inside the VM but not on 172.16.K.2; bind it to 0.0.0.0
```

**Proves:** the check runs from the host, as a user would connect, and the guest agent's
`/ready?check=tcp:8000` explains why it failed.

---

## 10. Workers

```bash
ca create jobs examples/python-worker
ca deploy jobs --kind worker
ca logs jobs | grep "worker tick" | tail -3
```

**Expect:**

- `running` after about 10 s of `booting` (the stability window).
- `"kind": "worker"`, with `internal_url`, `public_url` and `vm.port` all `null`.
- The logs show `worker tick 1`, `worker tick 2`, …

A worker that keeps crashing:

```bash
ca deploy jobs --kind worker --start "false"; echo "exit=$?"
```

**Expect** (after the health timeout):

- `health_check_failed`: `the worker did not stay up for 10s within 90s: ca-app is not active` (or
  `… is active` if the last probe caught it between restarts).
- `exit=1`.
- `ca status jobs` still shows the first worker running.

**Also:** `ca deploy jobs --kind worker --port 80` is rejected at once with exit code `2`.

---

## 11. No dependencies, no build

```bash
ca create hello examples/hello-python      # skip if it exists from Phase 1
ca deploy hello
ca logs hello --kind deploy
```

**Expect:**

- No `building` status: `queued` → `booting` → `running`.
- `"build": null`.
- The deploy log has no `building` line.

`hello-python` uses only the standard library, so it boots straight from `python312`.

---

## 12. JSON output and exit codes

```bash
ca --format json deploy hello; echo "exit=$?"
mkdir -p /tmp/ca-empty && ca create empty /tmp/ca-empty
ca deploy empty; echo "exit=$?"
ca --format json deploy empty; echo "exit=$?"
ca --format json status nope; echo "exit=$?"
```

**Expect:**

| Command | stdout | stderr | exit |
|---|---|---|---|
| `--format json deploy hello` | one line of JSON with `"status":"running"` | nothing (no progress lines) | `0` |
| `deploy empty` | | `error: no start command detected …` and `hint: deploy again with start_command, …` | `2` |
| `--format json deploy empty` | `{"code":"no_start_command","error":"…","hint":"…"}` | | `2` |
| `--format json status nope` | `{"code":"not_found","error":"project nope not found"}` | | `1` |

---

## 13. (Optional) A missing runtime image is reported, not hidden

```bash
sudo mv /var/lib/cloud-agent/images/node22.ext4 /tmp/
ca deploy web; echo "exit=$?"
sudo mv /tmp/node22.ext4 /var/lib/cloud-agent/images/
```

**Expect:**

- `failed`; `"error_code": "image_missing"`; `exit=1`.
- The error says `runtime image node22 is not installed on this host … build it with
  sudo images/build-runtime.sh node22`.

---

## 14. Crash in the middle of a build is recovered

```bash
ca deploy api --no-wait
sleep 5; ca deployments api | grep -m1 '"status"'     # "building"
pkill -9 -f 'target/debug/ca-api'                     # simulate a crash during the build
db -c "select id, state, attempts from jobs order by id desc limit 1"   # state = running
./scripts/dev-api.sh                                  # terminal 2 again
```

**Expect:**

- The startup log shows `re-queued jobs interrupted by the last shutdown jobs=1`, then `job started … attempt=2`.
- The host agent log (terminal 1) shows `build already running; waiting for it`: the restarted
  control plane joins the running build instead of starting a second one. If the build had
  already finished before the restart, it simply builds again; that is also correct.
- `ca deployments api` shows that deployment `running`.
- `curl -s localhost:7070/vms` shows exactly one `api` VM.

---

## 15. MCP (Claude Code)

The MCP server must be the new build. Restart Claude Code, or run `/mcp` and reconnect
`cloud-agent`. Then ask:

*"deploy ~/Desktop/cloud-agent/examples/node-express-pg on cloud-agent as project web2, then
deploy it again with build command `npm install left-pad-does-not-exist` and tell me what went
wrong"*

**Expect:**

- The first `deploy` returns the running deployment.
- The second returns an error result containing `"error_code": "build_failed"`.
- Claude then calls `get_logs` with `kind: build` and quotes npm's `404 Not Found` error.

---

## Clean up

The `ca` CLI has no `delete` command yet; the REST API does:

```bash
for p in api web jobs hello empty web2; do curl -s -X DELETE localhost:8080/projects/$p; done
```

The runtime images stay in `/var/lib/cloud-agent/images/`; they are reused by every later phase.

---

## Pass/fail checklist

| # | Check | Pass? |
|---|---|---|
| 1 | All automated tests pass, none SKIPPED | |
| 2 | `python312` and `node22` images built; base image unchanged | |
| 3 | Host agent lists the images and the guest agent; migration 2 applied | |
| 3b | A VM has a default route, DNS works, `pypi.org` resolves | |
| 4 | FastAPI deploy: `building` → `running`; app answers; pip output in `--kind build` | |
| 5 | Express deploy on `node22` answers | |
| 6 | (optional) both apps reach Postgres through their drivers | |
| 7 | Failed build: `build_failed` with pip's error, exit 1; old deployment still serves | |
| 8 | Crashing app: `health_check_failed` with console tail; old one still serves | |
| 9 | 127.0.0.1-only app: hint to bind 0.0.0.0 | |
| 10 | Worker runs with no port; crash-looping worker fails; `--port` with worker → exit 2 | |
| 11 | App without dependencies skips the build | |
| 12 | `--format json` output and exit codes 0 / 1 / 2 as in the table | |
| 13 | (optional) missing image → `image_missing` | |
| 14 | `kill -9` during a build: build joined, ends `running`, one VM | |
| 15 | MCP: failed deploy is an error result; Claude reads the build log | |

## Known limits (planned for later phases)

- **The URL still changes on every deploy.** The old deployment now serves until the new one is
  healthy, but the new VM has a new IP. The edge proxy that keeps `name.domain` stable is Phase 3.
- **No rollback yet.** Booting uses up the build artifact, so a previous version can't be rebooted
  without rebuilding. Phase 3 keeps the last 5 artifacts per project.
- **The health check is TCP, not HTTP.** An app that accepts connections but answers 500 counts as
  healthy. HTTP checks and per-app health paths come with the plan file in Phase 3.
- **Restarting the host agent stops every VM, and with it any running build.** That deployment
  fails, and you deploy again. Durable VMs are Phase 2A.
- **Build VMs are not in `GET /vms`,** so reconcile does not see them. The host agent removes
  half-finished build files when it starts.
- **Images don't update themselves.** Rebuild them with `images/build-runtime.sh` to get security
  updates.
- **npm only.** yarn and pnpm lockfiles are ignored (the analyzer notes it).
- **Custom Python build commands are run as written.** `--build "pip install …"` uses the system
  `pip`; to use the app's virtualenv, write `python3 -m venv .venv && .venv/bin/pip install …`.
- **Workers need the guest agent.** Without it, a worker can never pass its health check. The
  host agent log says so.

## Fixed during testing

Two problems that the automated tests could not catch (they use a fake host agent) showed up in
the real runs and are fixed on this branch:

1. **VMs had no default route** (check 3b). The network unit ran before the VM had its IP, so
   `ip route replace default …` failed with `Nexthop has invalid gateway`, silently. Builds then
   failed with `Temporary failure in name resolution`. Now it runs after `fcnet.service`, retries
   for up to 10 s, and fails loudly if the route never appears. (`crates/builder/src/lib.rs`,
   `net_unit`.)
2. **pip could not upgrade packages the image's Python got from apt** (check 4):
   `Cannot uninstall uvicorn 0.27.1, RECORD file not found … installed by debian`. Python apps now
   install into their own virtualenv, `/app/.venv`, and the build and app units put
   `/app/.venv/bin` first on `PATH`. (`crates/analyzer/src/lib.rs`, `crates/builder/src/lib.rs`.)

Also fixed earlier, in the image script: **`/tmp` in the base image was not world-writable**, so
`apt-get update` failed inside the chroot and apt used stale package lists (404 errors). The script
now sets `/tmp` to `1777` and makes `apt-get update` fail on any error. If your images were built
before that fix and check 2 worked, they are fine.
