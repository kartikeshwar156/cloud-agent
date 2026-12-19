# Phase 2 (Databases, round 1): how to check it works

Tick a box by changing `- [ ]` to `- [x]` (in VS Code's Markdown preview you can also click it).
Each check says what to run, what you should see, and what it proves. Work through them in order:
later checks reuse the `shop` and `store` projects.

What Phase 2 (round 1) adds:

1. **A database VM per project.** When the analyzer finds that an app needs Postgres or Redis, the
   control plane starts a separate microVM for that project's database: `shop-postgres`
   (PostgreSQL 18 with pgvector) or `shop-valkey` (Valkey 9, Redis-compatible). The app VM gets
   `DATABASE_URL` / `REDIS_URL` with that VM's real address.
2. **Durable VMs and volumes.** The database's data is on a **volume** (an ext4 file in
   `/var/lib/cloud-agent/volumes/`), not on the VM's root disk. The host agent saves the VM's spec,
   boots it again if it crashes (with backoff), stops it cleanly on Ctrl-C, and boots it again on
   start, with the **same IP**.
3. **Links.** Only the project's own app VMs can reach its database, and only on its port: one
   `iptables` rule per link in the `CA-LINKS` chain. Everything else between VMs is still dropped.
4. **Secrets.** Each database password is random, stored encrypted (AES-256-GCM) in the control
   plane's `secrets` table. The key is in `~/.config/cloud-agent/secret.key`. The API never shows a
   password (only `****`).
5. **Repair.** If a database VM disappears from the host, reconcile creates it again on its
   volume and its old IP, so running apps keep working.
6. **Interfaces:** `ca services NAME [add|show|logs|remove]`, `ca delete NAME [--delete-data]`, REST
   `/projects/{name}/services…`, and MCP tools `list_services`, `provision_service`,
   `get_service`, `service_logs`.

Not in this round (planned): MySQL, FerretDB (for MongoDB apps), backups.

**Note:** `examples/hello-python` has `DATABASE_URL` in its `.env.example`, so deploying it now
also starts a `hello-postgres` VM. That is expected.

---

## 0. Setup

```bash
cd ~/Desktop/cloud-agent
git switch phase-2-databases
export CA_DATABASE_URL=postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent
alias ca="$PWD/target/debug/ca"
alias db="psql $CA_DATABASE_URL"
alias vmssh="ssh -i ~/Desktop/FireCracker_Learning/ubuntu-24.04.id_rsa -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR"
```

Put these lines in every terminal you use below. `vmssh root@IP 'commands'` runs the commands
**inside** the VM with that IP and returns (as in Phase 1.5 check 3b). The extra options stop the
"host key changed" warnings: every new VM has a new key.

- [X] I am on branch `phase-2-databases` and the aliases are set.

---

## 1. Automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=$CA_DATABASE_URL cargo test
cargo clippy --workspace --all-targets
```

- [X] Every `test result:` line says `ok`; nothing prints `SKIPPED`.
- [X] Clippy prints no warnings for our code (the `rust-version` manifest warning is old and harmless).

New or changed tests:

| Suite | Tests | Covers |
|---|---|---|
| `api` → `tests/control_plane.rs` | 18 (6 new) | a database VM per project with a stable `DATABASE_URL` and a link; two projects get separate databases and links; reconcile repairs a missing database VM on its volume and IP; services API (list, add redis, logs, remove with/without data, delete project with/without data, secrets deleted); a missing `postgres18` image or a database that never gets ready fails the deploy |
| `api` (unit) | 2 | secrets: encrypt/decrypt, the wrong scope or key fails |
| `hostagent` | 6 (3 new) | saved specs round-trip; the network index and volumes are reserved; restart backoff |
| `network` | 3 (1 new) | the link rule allows one port from one tap to another, NEW connections only |
| `builder` | 6 (1 new) | volumes are mounted by UUID, and the app waits for them |
| `guest` | 3 (1 new) | `/ready?check=file:` is limited to `/run/` |
| `services` | 3 (2 new) | engine env vars; the masked connection URL |
| `analyzer` | 3 (1 new) | `pgvector` (Python and Node) means Postgres |

The old tests run in `shared` mode (the Phase 1 way) and still pass.

---

## 2. Build the database images (once)

```bash
sudo images/build-runtime.sh postgres18
sudo images/build-runtime.sh valkey9
ls -la /var/lib/cloud-agent/images/
/sbin/debugfs -R 'cat /etc/cloud-agent-runtime' /var/lib/cloud-agent/images/postgres18.ext4
/sbin/debugfs -R 'cat /etc/cloud-agent-runtime' /var/lib/cloud-agent/images/valkey9.ext4
```

`postgres18` takes a few minutes (apt). `valkey9` compiles Valkey from source (2–5 minutes).

- [X] `postgres18` ends with `==> installed: postgres (PostgreSQL) 18.x pgvector <version>` and `==> done: …/postgres18.ext4`.
- [X] `valkey9` ends with `==> installed: Valkey server v=9.x.x` and `==> done: …/valkey9.ext4`.
- [X] `ls` shows `node22.ext4  postgres18.ext4  python312.ext4  valkey9.ext4`.

**Proves:** the database engines are in their own images, built from your base image (which is not
changed). PostgreSQL comes from the official PGDG repository, because Ubuntu 24.04 only has 16.

| You see | Cause |
|---|---|
| `no valkey 9.x release found on github.com` | GitHub's API rate limit (60/hour): wait, or run with `VALKEY_VERSION=9.0.0` |
| `apt-get update` fails on `apt.postgresql.org` | network or proxy; try again |

---

## 3. Restart everything on the new code

Ctrl-C the host agent (terminal 1) and the control plane (terminal 2), then:

```bash
# terminal 1
./scripts/dev-hostagent.sh
# terminal 2
./scripts/dev-api.sh
```

Then, in terminal 3:

```bash
curl -s localhost:7070/health; echo
db -Atc "select version from _sqlx_migrations order by version"
db -c '\d secrets'
ls -la ~/.config/cloud-agent/secret.key
sudo iptables -S CA-LINKS
sudo iptables -S FORWARD | head -8
```

- [X] `/health` lists `"images":["node22","postgres18","python312","valkey9"]`.
- [x] Migrations `1 2 3`; the `secrets` table exists (scope, name, nonce, ciphertext, …).
- [x] `secret.key` exists with mode `-rw-------` (600). **Keep this file:** without it the stored
  database passwords cannot be decrypted.
- [x] `iptables -S CA-LINKS` prints just `-N CA-LINKS` (no links yet).
- [x] In `FORWARD`, the `-j CA-LINKS` jump comes before the `fc-tap+ … -j DROP` rule.

---

## 4. A FastAPI app gets its own PostgreSQL 18 VM

```bash
ca create shop examples/python-fastapi-postgres
ca deploy shop
ca logs shop --kind deploy
```

The first deploy also boots the database VM and runs `initdb` on its new volume (about 10–30 s
more than in Phase 1.5).

- [x] Progress: `queued` → `provisioning` → `building` → `booting` → `running`.
- [x] The deploy log has `postgres: created database VM shop-postgres at 172.16.N.2:5432; waiting until it is ready` and `postgres: ready after …s`.
- [x] The deployment's `services` entry: `"kind": "postgres", "ready": true`, `"detail": "database VM shop-postgres at 172.16.N.2:5432 (postgres18); injected DATABASE_URL, PGDATABASE, PGHOST, PGPASSWORD, PGPORT, PGUSER"`.

```bash
curl -s http://APP_IP:8000/; echo        # APP_IP: the internal_url from the deploy output
ca services shop
ca vms | grep -E '"id"|durable|volumes|guest_ip'
sudo ls -la /var/lib/cloud-agent/volumes/ /var/lib/cloud-agent/specs/
sudo du -h /var/lib/cloud-agent/volumes/shop-postgres.ext4
```

- [x] `curl` returns `"database": "PostgreSQL 18.x … on x86_64-pc-linux-gnu …"`.
- [x] `ca services shop` shows `"mode": "vm"`, `"vm": "shop-postgres"`, `"state": "running"`,
  `"volume": "shop-postgres"`, `"size_mib": 1024`, and
  `"connection": "postgres://app_shop:****@172.16.N.2:5432/app_shop"`, with the password masked.
- [x] `ca vms`: `shop-postgres` has `"durable": true` and `"volumes": ["shop-postgres"]`; the app VM is not durable.
- [x] `volumes/` has `shop-postgres.ext4` (1.0G apparent) and `shop-postgres.json`; `du` shows much
  less, because the file is sparse. `specs/` has `shop-postgres.json`.

**Proves:** the database runs in its own VM from the `postgres18` image, and the app reaches it over
the VM network with a password made for this project.

| You see | Cause |
|---|---|
| `image_missing` … `build-runtime.sh postgres18` | check 2 was skipped |
| `service_failed` with console lines | the database VM did not start: `ca services shop logs postgres` |
| `"mode": "shared"` | terminal 2 has `CA_SERVICES_MODE=shared` set |

---

## 5. Data is written to the database VM

```bash
curl -s -X POST "http://APP_IP:8000/notes?text=first"; echo
curl -s -X POST "http://APP_IP:8000/notes?text=second"; echo
curl -s http://APP_IP:8000/notes; echo
```

- [x] Two notes, ids 1 and 2.

Look at it from the host, in the database VM itself:

```bash
vmssh root@DB_IP 'runuser -u postgres -- psql -h /var/run/postgresql -d app_shop -c "select * from notes" -c "\dx"; findmnt /var/lib/ca-data'
```

`DB_IP` is the address in `ca services shop`.

- [x] Both rows; `\dx` lists `vector` (and `plpgsql`).
- [x] `findmnt` shows `/var/lib/ca-data` mounted from `/dev/vdb` (the volume) as `ext4`.

---

## 6. pgvector works

```bash
curl -s http://APP_IP:8000/vector; echo
```

- [x] `{"pgvector":"<version>","nearest_to_[1,0.05,0]":["a","c"]}`: `a` and `c` are the two
  vectors closest to `[1,0.05,0]`.

**Proves:** the `vector` extension is installed in the app's database, and nearest-neighbour search
(`<->`) works.

---

## 7. The data survives an app redeploy

```bash
ca deploy shop
ca logs shop --kind deploy | grep postgres
curl -s http://NEW_APP_IP:8000/notes; echo
```

- [x] The deploy log says `postgres: found database VM shop-postgres at 172.16.N.2:5432` (found, not created).
- [x] Both notes are still there.
- [x] `ca services shop` shows the same address. `ca vms` lists only one `shop-postgres`.

**Proves:** the app VM is replaced on every deploy, but the database VM and its password stay. The
new app gets the same `DATABASE_URL`.

---

## 8. The data survives a database VM crash

Kill the database VM's Firecracker process, as if it had crashed:

```bash
pgrep -af firecracker | grep shop-postgres     # the first number is its PID
sudo kill -9 PID
```

Watch terminal 1, then:

```bash
ca vms | grep -E '"id"|"state"|restarts'
curl -s http://APP_IP:8000/notes; echo
```

- [x] Terminal 1 logs `durable VM exited; booting it again id=shop-postgres`, then `durable VM booted again … restarts=1` (within a few seconds).
- [x] `ca vms` shows `shop-postgres` `running` with `"restarts": 1` and the same `guest_ip`.
- [x] After about 10–20 s, `curl` returns both notes again. The app was not redeployed.

```bash
ca services shop logs postgres --lines 40 | grep -i "database system"
```

- [x] A line `database system was interrupted` or `… not properly shut down; automatic recovery in progress`, then `database system is ready to accept connections`. Postgres replayed its log, and no committed row is lost.

**Proves:** the host agent's supervisor boots a crashed database VM again on the same IP with the
same volume.

---

## 9. The data survives a host agent restart

**Re-run this check after the fix (2026-12-19).** Ctrl-C used to kill the database VM at once (see
"Fixed during testing" at the end). The fix is in the host agent, so the host agent you stop must
already run the new code. First restart it once (Ctrl-C, `./scripts/dev-hostagent.sh`); that
restart may still say `interrupted` in the console. Then do the check:

Ctrl-C terminal 1 (the host agent). Watch what it prints, then start it again:

```bash
./scripts/dev-hostagent.sh
```

- [x] On Ctrl-C: `shutting down, stopping all VMs signal="SIGINT"`. Stopping takes a few seconds: the database VM gets up to 20 s to shut down cleanly.
- [x] Then `guest shut down cleanly work_dir=…/shop-postgres`, a few seconds after the Ctrl-C. Not
  `firecracker had already exited` or `guest did not shut down in time`.
- [x] On start: `booting durable VMs (databases) again vms=1`, then `durable VM booted again id=shop-postgres`.
- [x] `sudo ls /var/lib/cloud-agent/specs/` still has `shop-postgres.json`.

The app VM is gone (app VMs are not durable). Within 30 s, reconcile marks its deployment as
lost. Then redeploy:

```bash
ca deployments shop | grep -m2 -E '"status"|"error_code"'
ca deploy shop
curl -s http://APP_IP:8000/notes; echo
ca services shop logs postgres --lines 60 | grep -i "database system"
```

- [x] Before the redeploy, the newest deployment is `"status": "failed"` with `"error_code": "vm_lost"`.
  (`ca status shop` shows `"deployment": null` here: it shows only a deployment that is serving,
  and none is.)
- [x] After the redeploy, both notes are there, and `ca services shop` shows the same address as before.
- [x] The console has `database system was shut down at …` (a **clean** shutdown, no recovery), then `ready to accept connections`.
  `database system was interrupted` here means the VM was killed: check the Ctrl-C lines above.

**Proves:** Ctrl-C stops the database cleanly (SendCtrlAltDel, then the start script sends Postgres
a fast shutdown), and the host agent brings the database back on start, before anything else can
take its IP.

---

## 10. (Optional) The data survives a host reboot

```bash
sudo reboot
# after the reboot: start the host's Postgres if it does not start by itself, then terminals 1 and 2
ca deploy shop
curl -s http://APP_IP:8000/notes; echo
```

- [x] Terminal 1 logs `booting durable VMs (databases) again vms=1`.
- [x] Both notes are there after the redeploy.

**Proves:** volumes and specs are files in `/var/lib/cloud-agent/`, so they survive a reboot.
Nothing starts the host agent itself yet (no systemd unit); you start it as before.

---

## 11. One project cannot reach another project's database

Deploy a second Postgres app:

```bash
ca create store examples/node-express-pg
ca deploy store
ca services store
ca services shop
```

- [x] `store` gets its own `store-postgres` VM, with a different address and `app_store`.

From inside `store`'s app VM, try both databases. `STORE_APP_IP` is store's internal_url host;
`SHOP_DB` and `STORE_DB` are the two database addresses:

```bash
vmssh root@STORE_APP_IP 'for t in STORE_DB SHOP_DB; do timeout 3 bash -c "</dev/tcp/$t/5432" && echo "$t: open" || echo "$t: blocked"; done'
curl -s http://STORE_APP_IP:3000/; echo
sudo iptables -S CA-LINKS
```

- [x] `STORE_DB: open`, `SHOP_DB: blocked`.
- [x] Store's `curl` returns `PostgreSQL 18.x …`.
- [x] `CA-LINKS` has exactly one rule per app → database, for example
  `-A CA-LINKS -i fc-tap5 -o fc-tap3 -p tcp -m tcp --dport 5432 -m conntrack --ctstate NEW -j ACCEPT`.

**Proves:** a link opens one port from one VM to one other VM. Even if a project's password
leaked, other projects' VMs cannot connect to its database.

---

## 12. Valkey (Redis-compatible)

Add a Valkey VM to `shop` (the analyzer did not detect one):

```bash
ca services shop add redis
```

- [x] It prints the service with `"vm": "shop-valkey"`, `"image": "valkey9"`, `"requested": true`,
  `"ready": true`, `"connection": "redis://:****@172.16.N.2:6379/0"`.

Write a key inside the Valkey VM. The start script's env file has the password:

```bash
vmssh root@VALKEY_IP 'set -a; . /app/.cloud-agent.env; valkey-cli ping; valkey-cli --no-auth-warning -a "$CA_DB_PASSWORD" set greeting hello; valkey-cli --no-auth-warning -a "$CA_DB_PASSWORD" config get appendonly'
```

- [x] The first `ping` (no password) answers `NOAUTH Authentication required`.
- [x] `set` answers `OK`; `appendonly` is `yes` (the data is written to the volume).

The next deploy gives the app `REDIS_URL` and a second link:

```bash
ca deploy shop
ca deployments shop | grep -m1 -A3 '"kind": "redis"'
sudo iptables -S CA-LINKS | grep 6379
```

- [x] The redis service's detail says `injected REDIS_HOST, REDIS_PASSWORD, REDIS_PORT, REDIS_URL, VALKEY_URL`.
- [x] A link rule with `--dport 6379` for shop's new app tap.

Remove it without `--delete-data`, add it again, and check that the key is still there:

```bash
ca services shop remove redis
sudo ls /var/lib/cloud-agent/volumes/
ca services shop add redis
vmssh root@VALKEY_IP 'set -a; . /app/.cloud-agent.env; valkey-cli --no-auth-warning -a "$CA_DB_PASSWORD" get greeting'
```

- [x] `remove` prints `redis of shop: removed, data kept`; `shop-valkey.ext4` is still in `volumes/`.
- [x] After `add`, `get greeting` returns `hello`. It has the same password and the same data.

---

## 13. The services CLI, JSON output and errors

```bash
ca services shop show postgres
ca services shop logs postgres --lines 5
ca --format json services shop | head -c 300; echo
ca services shop show nosql; echo "exit=$?"
ca services shop show mysql; echo "exit=$?"
ca services shop remove postgres --delete-data; echo "exit=$?"
```

- [x] `show` prints one service; `logs --lines 5` prints the last 5 console lines.
- [x] `--format json` prints one JSON array.
- [x] `nosql`: `error: unknown service kind "nosql"; use postgres, redis, …`, `exit=2` (the request must change).
- [x] `mysql`: `error: shop has no mysql service`, `exit=1`.
- [x] `ca services shop show valkey` works too (`valkey` is another name for `redis`).
- [x] `--delete-data` without `--confirm` is refused by the CLI (`exit=2`) and nothing is deleted.

---

## 14. MCP (Claude Code)

Rebuild so the MCP server has the new tools (`cargo build`), then restart Claude Code's MCP
connection (`/mcp` → reconnect, or a new session). Ask Claude Code:

> List the services of the shop project, then show me the last 20 lines of its postgres console.

- [X] It calls `list_services` and then `service_logs` (name `shop`, kind `postgres`).
- [X] The answer has the address and the masked connection URL. No password appears anywhere.

---

## 15. Reconcile repairs a missing database VM

Delete `shop-postgres` behind the control plane's back. The host agent removes the VM and its
saved spec, but never the volume:

```bash
curl -s -X DELETE localhost:7070/vms/shop-postgres
sudo iptables -S CA-LINKS | grep 5432          # shop's link is gone
curl -s -X POST localhost:8080/admin/reconcile; echo
```

- [x] The report has `"repaired": ["shop-postgres"]` (if the periodic reconcile ran first, it
  is in terminal 2's log: `database VM was missing; created it again on its volume`).
- [x] `ca services shop` shows the same address as before.
- [x] Terminal 1 logs `link restored … target=shop-postgres`, and `iptables -S CA-LINKS` has
  shop's 5432 rule again.
- [x] `curl -s http://APP_IP:8000/notes` returns the notes. The app was not redeployed.

**Proves:** the database comes back on its old IP and volume, and the host agent restores the
links that running apps had to it.

---

## 16. Delete with and without the data

```bash
ca delete store
sudo ls /var/lib/cloud-agent/volumes/
db -c "select scope, name, length(ciphertext) from secrets order by scope"
```

- [x] `deleted store (database data kept)`; the `store` VMs are gone (`ca vms`).
- [x] `store-postgres.ext4` is still in `volumes/`, and `secrets` still has `service:store:postgres`.
  The value is encrypted: there is only a length, no readable password.

```bash
ca delete store --delete-data; echo "exit=$?"
ca delete shop --delete-data --confirm
sudo ls /var/lib/cloud-agent/volumes/ /var/lib/cloud-agent/specs/
db -c "select scope from secrets"
```

- [x] Without `--confirm`, the CLI refuses (`exit=2`).
- [x] `shop` is deleted with its data: no `shop-*` files in `volumes/` or `specs/`, and no
  `service:shop:*` secrets.

`store`'s volume and secret remain from the first delete (its project is gone). Remove them too
(no deploy needed; restart terminal 2 first if it runs code from before this fix):

```bash
ca create store examples/node-express-pg && ca delete store --delete-data --confirm
sudo ls /var/lib/cloud-agent/volumes/
db -c "select scope from secrets"
```

- [x] No `store-*` files in `volumes/`, and no `service:store:*` secrets.

---

## Clean up

```bash
for p in shop store hello api web jobs; do ca delete $p --delete-data --confirm 2>/dev/null; done
sudo ls /var/lib/cloud-agent/volumes/ /var/lib/cloud-agent/specs/
```

The images stay in `/var/lib/cloud-agent/images/`.

---

## Fixed during testing

- **Ctrl-C killed the database VMs instead of stopping them** (found in check 9, 2026-12-19). The
  terminal sends Ctrl-C (SIGINT) to every process in its foreground process group. The host
  agent started Firecracker in its own group, so each Firecracker got the SIGINT and exited
  at once, before the host agent could ask the guest to shut down. The log said
  `guest did not shut down in time` 43 ms after the Ctrl-C. Fixed:
  - Firecracker now runs in its own process group (`process_group(0)`), so only the host agent
    gets the Ctrl-C;
  - the host agent also stops the VMs cleanly on SIGTERM and SIGHUP (terminal closed);
  - on start, it finds Firecracker processes an earlier host agent left running (by their
    `--api-sock` under `/var/lib/cloud-agent/vms`) and stops them, cleanly first. Terminal 1 then
    logs `stopping a VM left running by an earlier host agent`. Expect this once for the old
    `net-1` VM from Phase 1.5 check 3b, still running since then;
  - the stop log now says which case happened: `guest shut down cleanly`,
    `firecracker had already exited …`, or `did not shut down in time`.
- **`--delete-data` left kept data behind** (found in check 16, 2026-12-19). It deleted only the
  databases recorded for the project. After `ca delete store` (data kept) and `ca create store`,
  nothing is recorded until a deploy, so the old volume and password stayed while the CLI said
  `database data deleted`. Now `ca delete` and `ca services NAME remove KIND` with
  `--delete-data --confirm` also find kept data by the project's name.
- **Check 9 used `ca status` to find the lost deployment**, but `ca status` shows only a serving
  deployment. Now it uses `ca deployments`.

---

## Known limits (planned for later)

- **MySQL, FerretDB (MongoDB apps), backups** are round 2 of Phase 2. A MySQL or MongoDB app still
  gets only the shared/pending status from Phase 1.
- One host: a database VM and its apps must be on the same host (links are local `iptables` rules).
- The host agent is not a systemd service yet: after a host reboot you start it yourself.
- No resizing of volumes and no `ca` command to change a database's memory or size yet.
- The database password is rotated only by deleting the data.

---

## Checklist

- [ ] 1. Automated tests and clippy pass
- [ ] 2. `postgres18` and `valkey9` images built
- [ ] 3. Host agent lists the images; migration 3; secret key file is 600; `CA-LINKS` chain in place
- [ ] 4. FastAPI app answers `PostgreSQL 18`; `shop-postgres` is durable with a volume
- [ ] 5. Rows are written; the volume is mounted in the database VM
- [ ] 6. pgvector nearest-neighbour search works
- [ ] 7. Rows survive an app redeploy (`found`, same URL)
- [ ] 8. Rows survive a database VM crash (supervisor, `restarts: 1`)
- [ ] 9. Rows survive a host agent restart (clean Postgres shutdown)
- [ ] 10. (optional) Rows survive a host reboot
- [ ] 11. `store` cannot reach `shop`'s database; one link rule per app → database
- [ ] 12. Valkey: password required, AOF on, key survives remove/add
- [ ] 13. Services CLI, JSON output and exit codes
- [ ] 14. MCP: `list_services` and `service_logs` from Claude Code
- [ ] 15. Reconcile repairs a deleted database VM on its IP; the app's link comes back
- [ ] 16. Delete keeps the data; `--delete-data --confirm` removes volumes, specs and secrets
