# Phase 2, round 2 (MySQL, MongoDB apps, backups, app volumes, app size): how to check it works

Tick a box by changing `- [ ]` to `- [x]` (in VS Code's Markdown preview you can also click it).
Each check says what to run, what you should see, and what it proves. Work through them in order:
later checks reuse the projects of earlier ones.

What round 2 adds:

1. **MySQL 8.4** (`<project>-mysql`): apps that use MySQL get `DATABASE_URL=mysql://…` and `MYSQL_*`.
2. **FerretDB 2** (`<project>-ferretdb`): apps that use MongoDB get `MONGODB_URI`. FerretDB speaks the
   MongoDB protocol and stores the data in a Postgres in the same VM. (MongoDB itself may not be
   offered as a service, because of its licence.)
3. **Backups** of every database and app volume with `ca backups NAME create`. Automatic daily
   backups exist too, but are **off by default** (meant as a premium feature later). A
   backup is a copy of the whole volume, taken while the VM is paused for a moment (milliseconds).
   `restore` first backs up what it replaces, so it can be undone.
4. **App volumes:** `ca volume NAME add /data` gives the app itself a disk that survives deploys
   (uploads, SQLite).
5. **Resizing:** volumes can grow (never shrink).
6. **App size:** `ca deploy NAME --memory 1024 --cpus 2` sets the memory and CPUs of a web app or
   worker. Later deploys keep it. Default: 512 MB, 1 CPU; at most 4096 MB, 4 CPUs.
7. **Out-of-memory message:** if an app runs out of memory, the deploy error or `ca status` says so,
   and which `--memory` to try.

Not in this round, on purpose: waiting for the old app to finish its requests before it is stopped
(graceful shutdown), and blob storage for uploads (round 3). See `Notes/Phase_Based_Plan.md`.

**Changed from the plan:** the plan said nightly *dumps* (`pg_dump`, `mysqldump`). Copies of the
volume are used instead: they work the same for all four engines and for app volumes, and restoring
gives back exactly the same disk. The price: a backup can only be restored as a whole, not one table.

**Do I have to repeat the round 1 checks?** No. Check 15 repeats the parts of round 1 whose code
changed (clean stop, restart, same data).

---

## 0. Setup

In **every** terminal you use:

```bash
cd ~/Desktop/cloud-agent
git switch phase-2-round-2
source phase_Tests/helpers.sh
```

`helpers.sh` gives you shortcuts, so there is **no address to copy or replace** in this file; run the
commands as they are:

| Shortcut | What it does |
|---|---|
| `app notes /path` | GET that path of the project's running app |
| `dbip shop mysql` | prints the address of the project's database VM |
| `vmssh IP 'commands'` | runs commands inside the VM with that address |
| `lastbackup shop mysql manual` | prints the id of the newest backup (source and reason optional) |

- [x] I am on branch `phase-2-round-2` and `ca projects` works.

---

## 1. Automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=$CA_DATABASE_URL cargo test --workspace
cargo clippy --workspace --all-targets
```

- [x] Every `test result:` line says `ok`; nothing prints `SKIPPED`. (77 tests; 20 are new.)
- [x] Clippy prints no warnings for our code (the `rust-version` manifest warning is old and harmless).

---

## 2. Build the two new images (once)

```bash
sudo images/build-runtime.sh mysql84
sudo images/build-runtime.sh ferretdb2
ls /var/lib/cloud-agent/images/
```

A few minutes each (downloads from repo.mysql.com, apt.postgresql.org and github.com).

- [x] `mysql84` ends with `==> installed: MySQL 8.4.x …` and `==> done: …/mysql84.ext4`.
- [x] `ferretdb2` ends with `==> installed: FerretDB 2.7.0, documentdb 0.107.0, postgres (PostgreSQL) 17.x …` and `==> done: …/ferretdb2.ext4`.
- [x] `ls` shows six images: `ferretdb2 mysql84 node22 postgres18 python312 valkey9`.

A line `rehash: warning: skipping ca-certificates.crt …` is harmless.

---

## 3. Restart everything on the new code

Ctrl-C terminal 1 (host agent) and terminal 2 (control plane), then start both again:

```bash
# terminal 1
./scripts/dev-hostagent.sh
# terminal 2
./scripts/dev-api.sh
```

In terminal 3:

```bash
curl -s localhost:7070/health; echo
db -Atc "select version from _sqlx_migrations order by version"
sudo ls -d /var/lib/cloud-agent/backups
```

- [x] `/health` lists all six images.
- [x] Migrations `1 2 3 4 5`.
- [x] `/var/lib/cloud-agent/backups` exists.

---

## 4. A MySQL app gets its own MySQL VM

```bash
ca create shop examples/python-mysql
ca deploy shop
app shop
app shop
ca services shop
```

- [x] The deploy ends with `running`; its `services` entry says `database VM shop-mysql at 172.16.N.2:3306 (mysql84); injected DATABASE_URL, MYSQL_DATABASE, …`.
- [x] `app shop` returns `{"visits":1,"mysql":"8.4.x"}`, then `"visits":2`.
- [x] `ca services shop` shows `"connection": "mysql://app_shop:****@…"` (password masked).

```bash
ca deploy shop
app shop
```

- [x] `"visits":3`: the data survived the redeploy.

| You see | Cause |
|---|---|
| `image_missing` | check 2 was skipped, or terminal 1 was not restarted after it |
| `service_failed` | `ca services shop logs mysql` shows why |

---

## 5. A MongoDB app gets its own FerretDB VM

```bash
ca create docs examples/python-mongo
ca deploy docs
app docs
app docs
ca deploy docs
app docs
```

- [x] `running`; the service detail says `database VM docs-ferretdb at 172.16.N.2:27017 (ferretdb2); injected MONGODB_DATABASE, MONGODB_URI, MONGO_URL`.
- [x] `"visits"` goes 1, 2 and, after the redeploy, 3. `"database"` is `app_docs`.

Other projects can't reach it. From shop's app VM, try both databases:

```bash
SHOP_VM=$(ca --format json status shop | python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment"]["vm"]["guest_ip"])')
for t in "$(dbip shop mysql)/3306" "$(dbip docs mongo)/27017"; do
  vmssh $SHOP_VM "timeout 3 bash -c '</dev/tcp/$t' 2>/dev/null && echo '$t open' || echo '$t blocked'"
done
```

- [x] The first (shop's own MySQL) is `open`, the second (docs' FerretDB) is `blocked`.

**Proves:** an unchanged pymongo app works with FerretDB, with a password, on a kept volume, and the
VM-to-VM firewall covers the new engines too.

---

## 6. MySQL and Postgres in the same project (optional)

```bash
ca services shop add postgres
ca deploy shop
ca logs shop --kind deploy | grep DATABASE_URL
app shop
```

- [x] The log says `DATABASE_URL is already set by another database; mysql apps use MYSQL_URL`.
- [x] `app shop` still counts up (the example uses `MYSQL_URL`).

**Proves:** with both, `DATABASE_URL` is always Postgres, and it does not depend on the order in
which they were added.

---

## 7. Back up and restore a database

```bash
app shop                              # remember the number
ca backups shop create mysql
app shop; app shop                    # two more visits
ca backups shop
ca backups shop restore $(lastbackup shop mysql manual) --confirm
app shop
```

- [x] `create` prints a table row: source `mysql`, reason `manual`, and `PAUSED` well under a second.
- [x] `restore` prints `restored shop-mysql-…; restarted shop-mysql` and `the data it replaced is in backup shop-mysql-…`.
- [x] After the restore, the number is **one more than the one you remembered**: the two later visits are gone.
- [x] The app was not redeployed. It reconnected by itself to the same address.

Undo the restore, with the copy it made:

```bash
ca backups shop restore $(lastbackup shop mysql pre-restore) --confirm
app shop
```

- [x] The number continues after the two later visits (remembered + 4).

Without `--confirm` nothing happens:

```bash
ca backups shop restore $(lastbackup shop mysql manual); echo "exit=$?"
```

- [x] The CLI refuses, `exit=2`.

**Proves:** a backup is the data at one moment, a restore brings exactly that back, and a restore
made by mistake can be undone.

---

## 8. A backup while the database is being written to

This starts a loop in the MySQL VM that inserts rows as fast as it can, then backs up in the middle:

```bash
DB=$(dbip shop mysql)
SQL='mysql --no-defaults -uroot --socket=/run/mysqld/mysqld.sock app_shop'
vmssh $DB "$SQL -e 'create table if not exists busy (id int auto_increment primary key, pad char(200))'"
vmssh $DB "nohup bash -c 'while true; do echo \"insert into busy (pad) values (1);\"; done | $SQL' >/dev/null 2>&1 </dev/null &"
sleep 5
echo "before: $(vmssh $DB "$SQL -Ne 'select count(*) from busy'")"
ca backups shop create mysql
echo "after:  $(vmssh $DB "$SQL -Ne 'select count(*) from busy'")"
ca backups shop restore $(lastbackup shop mysql manual) --confirm
echo "restored: $(vmssh $DB "$SQL -Ne 'select count(*) from busy'")"
vmssh $DB "mysqlcheck --no-defaults -uroot --socket=/run/mysqld/mysqld.sock app_shop"
```

- [x] `restored` is between `before` and `after`.
- [x] `mysqlcheck` says `OK` for every table.

**Proves:** a copy taken under load is usable. To the database it looks like the disk after a power
cut, and it recovers: every row committed before the backup is there, and nothing is half-written.

---

## 9. Without a volume, an app's files are lost on every deploy

```bash
ca create notes examples/python-notes-volume
ca deploy notes
app notes '/add?text=lost'
ca deploy notes
app notes
```

- [x] First `{"notes": ["lost"], "on_volume": false}`, then `{"notes": [], …}`: the file was on the app VM's own disk.

Now give it a disk:

```bash
ca volume notes add /etc; echo "exit=$?"
ca volume notes add /data --size 512M
ca deploy notes
app notes '/add?text=first'
ca deploy notes
app notes '/add?text=second'
ca volume notes
```

- [x] `/etc` is refused: `/etc is used by the system; mount the volume elsewhere …`, `exit=2`.
- [x] After the second deploy: `{"notes": ["first", "second"], "on_volume": true}`.
- [x] `ca volume notes` shows `"mount": "/data"`, `"size_mib": 512`, and `attached_to` the running VM.

---

## 10. A broken deploy of an app with a volume

A disk can be attached to one VM only. So for these apps the old VM is stopped just before the new
one boots, but it is kept until the new one is healthy:

```bash
ca deploy notes --start "python3 nope.py"
ca logs notes --kind deploy
app notes
```

This deploy takes about 90 s: the health check waits that long before it gives up.

- [x] `failed (health_check_failed)`.
- [x] The deploy log has `stopping the current deployment to hand over volume notes-data (kept until this one is healthy)` and then `started the previous deployment notes-… again`.
- [x] `app notes` answers again with both notes (right after the failure it may need a few seconds).
- [x] `ca logs notes` still shows why it failed: `can't open file '/app/nope.py'`.

**Proves:** a broken version does not leave the app down or lose its data. **Know the limit:** the
app was down while the broken version was being tried. Apps without a volume are not: there the old
version keeps serving, as before.

---

## 11. Back up, restore and resize the app's volume

```bash
ca backups notes create volume
app notes '/add?text=oops'
ca backups notes restore $(lastbackup notes volume manual) --confirm
sleep 5; app notes
ca volume notes resize --size 2G
sleep 5; app notes
ca volume notes resize --size 1G; echo "exit=$?"
```

- [x] After the restore, `oops` is gone.
- [x] The resize prints `"size_mib": 2048`, and the notes are still there.
- [x] Shrinking is refused: `volumes can only grow`.

The same for a database:

```bash
ca services shop resize mysql --size 4G | grep size_mib
vmssh $(dbip shop mysql) 'df -h /var/lib/ca-data'
app shop
```

- [x] `"size_mib": 4096`; inside the VM the disk is about 4 GB; the app still works.

---

## 12. Removing a volume keeps its data unless you ask

```bash
ca volume notes remove --delete-data --confirm; echo "exit=$?"
ca volume notes remove
ca deploy notes
app notes
ca volume notes add /data
ca deploy notes
app notes
```

- [x] The first is refused: `the volume is in use by the running app`, hint `stop it first: ca stop notes`.
- [x] After `remove` and a deploy: no notes, `"on_volume": false`.
- [x] After adding it again and a deploy: the notes are back, and the size is still 2048.

---

## 13. Automatic backups (off by default)

First, that they are off. Skip this box if terminal 2 has run for less than 15 minutes:

```bash
ca backups shop | grep -c daily
```

- [x] `0`: no `daily` backups were made by themselves. (Any from before this change don't count.)

Then that they work when switched on, here with one every minute. Ctrl-C terminal 2, then:

```bash
# terminal 2
CA_BACKUP_INTERVAL_SECS=60 ./scripts/dev-api.sh
```

Wait about two and a half minutes, then in terminal 3:

```bash
ca backups notes
ca backups shop
```

- [x] Both have `daily` backups, about a minute apart, for every database and volume.

Pretend they are 8 days old, to see old ones being deleted (default: kept for 7 days):

```bash
sudo ls /var/lib/cloud-agent/backups | grep -c json
sudo sed -i -E 's/("created_at_unix": )[0-9]+/\11/' /var/lib/cloud-agent/backups/notes-data-*.json
sleep 70
ca backups notes
```

- [x] The old `notes` backups are gone; new `daily` ones are there. `ca backups shop` still has all of its own.

Then Ctrl-C terminal 2 and start it normally again: `./scripts/dev-api.sh`. That switches them off
again; at 60 s they would pile up every minute.

- [x] Terminal 2 runs without `CA_BACKUP_INTERVAL_SECS` again.

---

## 14. Backups outlive the project

```bash
ca backups docs create
ca delete docs --delete-data --confirm
sudo ls /var/lib/cloud-agent/volumes/ | grep docs; echo "(nothing above: the volume is gone)"
ca backups docs
ca backups docs restore $(lastbackup docs mongo manual) --confirm
ca create docs examples/python-mongo
ca deploy docs
app docs
```

- [x] `delete` says `data deleted; backups are kept until they expire`.
- [x] `ca backups docs` still lists the backup, although the project is gone.
- [x] After the restore and a new deploy, the visits go on from before (4), instead of starting at 1.

To delete a backup for good:

```bash
ca backups docs delete $(lastbackup docs) --confirm
```

- [x] `deleted backup docs-ferretdb-…`.

---

## 15. Restart of the host agent (repeats round 1's check 9)

Ctrl-C terminal 1, wait until it ends, and start it again with `./scripts/dev-hostagent.sh`. Then:

```bash
ca vms | grep -E '"id"|"state"'
for p in shop docs notes; do ca deploy $p >/dev/null 2>&1; app $p; done
```

- [x] On Ctrl-C: `guest shut down cleanly` for every database VM, and for the `notes` app VM (it has a volume).
- [x] On start: `booting durable VMs (databases) again`.
- [x] After the deploys, all three apps answer with their earlier data.

(App VMs are not started again by themselves after a host agent restart; a deploy does it, as in round 1.)

---

## 16. MCP (Claude Code)

`cargo build`, then reconnect the MCP server in Claude Code (`/mcp`, or a new session). Ask:

> Back up the shop project with cloud-agent, then list its backups.

- [x] It calls `create_backup` and `list_backups`, and shows the new backup.

> Restore the newest manual mysql backup of shop.

- [x] It asks you before it calls `restore_backup` (or the tool refuses without `confirm`).

---

## 17. Choose an app's memory and CPUs

`examples/python-memory` answers with the size of the VM it runs in.

```bash
ca create mem examples/python-memory
ca deploy mem
app mem
ca deploy mem --memory 1024 --cpus 2
app mem
ca deploy mem
app mem
```

- [x] First: about `"memory_mb": 481, "cpus": 1` (512 MB, minus what Linux keeps for itself).
- [x] With the options: about `"memory_mb": 984, "cpus": 2`.
- [x] The last deploy, without options, still has 984 and 2: the size was saved.
- [x] `ca status mem` shows `"mem_mib": 1024` and `"vcpus": 2` in the deployment.

```bash
ca deploy mem --memory 8G
ca deploy mem --cpus 9
```

- [x] Refused: `memory must be 128 to 4096 MB` and `cpus must be 1 to 4`. Nothing is deployed.

---

## 18. An app that runs out of memory says so

While it is running: `/eat` uses more and more memory, until Linux kills the app and systemd starts
it again.

```bash
ca deploy mem --memory 512 --cpus 1
app mem /eat
sleep 35
ca status mem | grep warning
app mem
```

- [x] `app mem /eat` gets no answer.
- [x] The warning: ``the app ran out of memory (512 MB); give it more with `ca deploy mem --memory 1024` ``.
- [x] `app mem` answers again: the app was restarted.

```bash
ca deploy mem --memory 1024
ca status mem | grep warning
```

- [x] `"warning": null`: the new deployment starts clean.

During a deploy: this start command uses up the memory at once.

```bash
ca deploy mem --memory 256 --start 'python3 -c "x=[bytearray(10**7) for _ in iter(int,1)]"'
app mem
```

- [x] After about 90 seconds: `failed (out_of_memory)`, and the error starts with `the app ran out of memory (256 MB)`.
- [x] `app mem` still answers with 984: the old version kept serving.

The 256 MB was saved too, so the next `ca deploy mem` needs `--memory` again if you want more.

---

## Clean up

```bash
for p in shop docs notes mem; do ca delete $p --delete-data --confirm; done
for p in shop docs notes; do while id=$(lastbackup $p 2>/dev/null) && [ -n "$id" ]; do ca backups $p delete "$id" --confirm; done; done
sudo ls /var/lib/cloud-agent/volumes/ /var/lib/cloud-agent/backups/
```

- [x] No `shop`, `docs` or `notes` files are left.

---

## Already checked before you started

Tried on real Firecracker VMs, on this machine, in a separate sandbox without root (own network,
folders and control-plane database; your host agent, volumes and images were not touched): building
both images with `build-runtime.sh`, and checks 4, 5 (without the firewall part), 7, 8 (MySQL and
Postgres), 9 to 12, 13 (the schedule, not the expiry), 14 (with an app volume) and 15, plus a control
plane killed in the middle of check 10. Check 6 and the expiry are covered by automated tests only.

In that sandbox, mounting the VMs' disks on the host was replaced by a stand-in, because a real
loop mount needs root. So your run is the first with the real mounts, your real firewall and `sudo`.

Checks 17 and 18 were tried there too, with a version of the same app that differs only in details: the size
inside the VM (also 3 CPUs), the saved size, the limits, the warning while running, and deploys that
fail for lack of memory: a Python worker and a Node web app. (Node stops by itself with `JavaScript
heap out of memory` before Linux has to act; that is recognised as well.)

Found and fixed there:

- MySQL did not start: it wants a folder for file imports that the image does not have. File
  import/export on the server is now switched off.
- FerretDB's Postgres logged a job every 2 seconds and stored a row for each run, which would slowly
  have filled the volume. Both are off.
- A command right after `ca deploy` (like `ca volume … add`) was refused with `a deploy is in
  progress` while the old VM was still being removed. It now waits for that.

Found in check 14 on the real setup, and fixed:

- `ca delete docs --delete-data --confirm` failed with `volume docs-ferretdb is attached to VM
  docs-ferretdb`: the 30-second check ran while the database VM was being removed, took it for lost
  and created it again. A database that is being deleted is now marked as such first, and the check
  leaves it alone. If a delete fails halfway, run it again.

---

## Known limits

- **Backups are on the same disk as the data** (`CA_BACKUP_DIR` can point to another one). They help
  against a bad migration or a deleted table, not against a broken disk. Copies to another machine
  are not built yet.
- **Automatic backups are off.** Without `ca backups NAME create` there is nothing to go back to. To
  switch them on: `CA_BACKUP_INTERVAL_SECS=86400 ./scripts/dev-api.sh`.
- More memory is never given automatically, and database VMs have a fixed size. The build step always
  has 2048 MB; `--memory` does not change it.
- The out-of-memory warning comes with the next reconcile, so up to 30 seconds later. A VM booted
  before this change never reports it; deploy the app once.
- When a new version takes over, the old VM is stopped at once. A request it was working on at that
  moment is lost.
- A restore replaces the whole database or volume; single tables can't be restored.
- A restore or a resize restarts the database VM (a few seconds without it).
- Apps with a volume are down for a few seconds on each deploy, and for up to the health check's
  90 s when the new version is broken.
- One volume per app. Volumes can't shrink.
- FerretDB does not support every MongoDB feature; https://docs.ferretdb.io lists the differences.
- `ca delete --delete-data` keeps the backups until they expire (7 days by default). Delete them with
  `ca backups NAME delete ID --confirm` if the data must be gone now.

---

## Checklist

- [ ] 1. Automated tests and clippy pass
- [ ] 2. `mysql84` and `ferretdb2` images built
- [ ] 3. Six images, migration 5, backups folder
- [ ] 4. MySQL app counts visits; they survive a redeploy
- [ ] 5. MongoDB app works on FerretDB; other projects can't reach it
- [ ] 6. (optional) MySQL and Postgres in one project
- [ ] 7. Backup, restore, and undo the restore
- [ ] 8. A backup under load is complete and not damaged
- [ ] 9. App volume keeps files across deploys
- [ ] 10. A broken deploy brings the old version back
- [ ] 11. Volume and database: restore, grow, no shrinking
- [ ] 12. Removing a volume keeps the data unless asked
- [ ] 13. Automatic backups: off by default, work when switched on, old ones are deleted
- [ ] 14. Backups outlive the project and can bring it back
- [ ] 15. Clean stop and restart of the host agent
- [ ] 16. MCP: backups from Claude Code
- [ ] 17. An app's memory and CPUs can be chosen and are kept
- [ ] 18. Running out of memory is reported, with what to do
