# Phase 2, round 3 (blob storage): how to check it works

Tick a box by changing `- [ ]` to `- [x]` (in VS Code's Markdown preview you can also click it).
Work through the checks in order: later ones reuse the projects of earlier ones.

What round 3 adds:

1. **A private bucket per project** for photos and other uploads. A project gets one by itself when
   its code uses an S3 library (`boto3`, `@aws-sdk/client-s3`, …), or with `ca storage NAME add`.
2. **One storage VM for all projects** (`ca-storage`, running Garage). It starts with the first
   bucket and is removed after the last one.
3. **Nothing to set up in the app:** it gets `S3_ENDPOINT`, `S3_BUCKET`, the key and the `AWS_*` names
   that S3 libraries read by themselves.
4. **Upload and download links,** so the browser sends and loads files directly.
5. **A size limit per project:** 1 GB, changed with `ca storage NAME add --limit 5G`.

```
 browser ──(signed link)──► ca-storage VM ◄──3900── photos app VM ──► photos-postgres VM
                            app-photos-files                          (only the file names)
                            app-album-files  ◄──3900── album app VM
```

Not in this round: links that work from the internet (needs the proxy of Phase 3), public buckets,
and backups of the files (see "Known limits").

**Do I have to repeat the round 2 checks?** No. Only deleting and reconcile changed, and checks 9 to
11 here cover both.

---

## 0. Setup

In **every** terminal you use:

```bash
cd ~/Desktop/cloud-agent
git switch phase-2-round-3
source phase_Tests/helpers.sh
```

New shortcuts in `helpers.sh`:

| Shortcut | What it does |
|---|---|
| `vmip ca-storage` | prints the address of the VM with that id |
| `appip photos` | prints the address of the project's running app VM |
| `jsonget NAME` | reads JSON and prints one field of it, e.g. `app photos '/links?name=a.txt' \| jsonget upload` |

- [x] I am on branch `phase-2-round-3` and `ca projects` works.

---

## 1. Automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=$CA_DATABASE_URL cargo test --workspace
cargo clippy --workspace --all-targets
```

- [x] Every `test result:` line says `ok`; nothing prints `SKIPPED`. (88 tests; 11 are new.)
- [x] Clippy prints no warnings for our code (the `rust-version` manifest warning is old and harmless).

---

## 2. Build the storage image (once)

```bash
sudo images/build-runtime.sh garage2
ls /var/lib/cloud-agent/images/
```

- [x] It ends with `==> installed: garage v2.6.0 …` and `==> done: …/garage2.ext4`.
- [x] `ls` shows seven images: `ferretdb2 garage2 mysql84 node22 postgres18 python312 valkey9`.

---

## 3. Restart on the new code

Ctrl-C terminal 1 and terminal 2, then start both again:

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
```

- [x] `/health` lists all seven images.
- [x] Migrations `1 2 3 4 5 6`.

---

## 4. The photo app gets a bucket by itself

```bash
ca create photos examples/python-photos
ca deploy photos
app photos '/put?name=hello.txt&text=hi'
app photos '/get?name=hello.txt'
ca storage photos
```

- [x] The deploy ends with `running`; its `services` list has `bucket app-photos-files at http://172.16.N.2:3900 (at most 1024 MB); injected AWS_ACCESS_KEY_ID, …`.
- [x] `{"stored":"hello.txt","bytes":2}`, then `{"text":"hi"}`.
- [x] `ca storage photos` shows `"files": 1`, `"limit_mib": 1024`, `"state": "running"`, and the **names** of the variables, but no secret key.

**Proves:** the app uses storage with no settings at all; `boto3` found everything in its environment.

---

## 5. Files survive a redeploy

```bash
ca deploy photos
app photos '/get?name=hello.txt'
```

- [x] `{"text":"hi"}` again, although the app VM is a new one.

---

## 6. Upload in the browser

```bash
ca --format json status photos | python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment"]["internal_url"])'
```

Open that address in the browser on this machine and choose a photo.

- [x] It says `Uploaded …` and the photo appears. After reloading the page it is still there.
- [x] In the browser's developer tools (F12, Network), the `PUT` request goes to port **3900** (the storage), not to the app's port 8000.

**Proves:** the file goes straight to the bucket; the app only made the link and stored the name.

---

## 7. A link opens one file only

```bash
UP=$(app photos '/links?name=note.txt' | jsonget upload)
DOWN=$(app photos '/links?name=note.txt' | jsonget download)
curl -s -o /dev/null -w '%{http_code}\n' -X PUT --data-binary 'sent with a link' "$UP"
curl -s "$DOWN"; echo
curl -s -o /dev/null -w '%{http_code}\n' "${DOWN/note.txt/hello.txt}"
curl -s -o /dev/null -w '%{http_code}\n' "${DOWN%%\?*}"
```

- [x] `200`, then `sent with a link`.
- [x] `403` for the link changed to another file, and `403` without the signature.

---

## 8. Projects can't reach each other's files

```bash
ca create album examples/python-photos
ca deploy album
app album '/put?name=mine.txt&text=album'
app album '/other?bucket=app-photos-files'
app album '/other?bucket=app-album-files'
```

- [x] `{"result":"refused","code":"AccessDenied"}` for the photos bucket, `{"result":"OPEN"}` for its own.

A project without a bucket can't even connect, and nobody can reach the admin port:

```bash
ca create plain examples/hello-python
ca deploy plain
S=$(vmip ca-storage)
vmssh $(appip plain) "timeout 3 bash -c '</dev/tcp/$S/3900' 2>/dev/null && echo open || echo blocked"
vmssh $(appip photos) "timeout 3 bash -c '</dev/tcp/$S/3900' 2>/dev/null && echo open || echo blocked"
vmssh $(appip photos) "timeout 3 bash -c '</dev/tcp/$S/3903' 2>/dev/null && echo open || echo blocked"
ca vms | grep -c '"id": "ca-storage"'
```

- [x] `blocked`, `open`, `blocked`.
- [x] `1`: both projects share one storage VM.

---

## 9. The size limit

```bash
ca storage photos add --limit 50M | grep limit_mib
app photos '/put?name=big.bin&mb=60'
app photos '/put?name=small.bin&mb=10'
ca storage photos add --limit 1G | grep limit_mib
app photos '/put?name=big.bin&mb=60'
ca storage photos add --limit 900G; echo "exit=$?"
```

- [x] With 50 MB: `{"refused":"… quota …"}` for 60 MB, `{"stored":"small.bin",…}` for 10 MB.
- [x] With 1 GB, the 60 MB file is stored. The app was not redeployed.
- [x] 900 GB is refused: `the limit must be 1 to 20480 MB`, `exit=2`.

---

## 10. The storage VM crashes, or disappears

Power cut: kill its process. The host agent boots it again.

```bash
sudo kill -9 $(curl -s localhost:7070/vms | python3 -c 'import json,sys; print(next(v["pid"] for v in json.load(sys.stdin) if v["id"]=="ca-storage"))')
sleep 20
app photos '/get?name=hello.txt'
```

Now remove the VM completely. Reconcile creates it again:

```bash
curl -s -X DELETE localhost:7070/vms/ca-storage
sleep 60
app photos '/get?name=hello.txt'
app album '/get?name=mine.txt'
```

- [x] After the crash: `{"text":"hi"}`.
- [x] After the removal: `{"text":"hi"}` and `{"text":"album"}`. Terminal 2 says `storage VM was missing; created it again on its volume`.

Last, restart the host agent: Ctrl-C terminal 1, wait until it ends, and start it again. Then:

```bash
for p in photos album; do ca deploy $p >/dev/null 2>&1; done
app photos '/get?name=hello.txt'
app album '/get?name=mine.txt'
```

- [x] Both files are still there. On Ctrl-C, terminal 1 said `guest shut down cleanly` for `ca-storage` too.

---

## 11. Removing storage

Without `--delete-data`, the files are kept:

```bash
ca storage album remove
app album '/get?name=mine.txt'
ca deploy album >/dev/null 2>&1; app album '/get?name=mine.txt'
```

- [x] After `remove`, the app can't read the file (`Internal Server Error`).
- [x] After the deploy it can: `{"text":"album"}`. (The app uses `boto3`, so the deploy adds its bucket again.)

With it, they are gone. Meanwhile, reconcile is forced to run again and again (the bug of round 2's
check 14 must not come back):

```bash
ca delete album --delete-data
ca delete album --delete-data --confirm &
for i in $(seq 20); do curl -s -X POST localhost:8080/admin/reconcile | grep -o '"repaired":[^]]*]'; sleep 0.3; done | sort | uniq -c
wait
app photos '/get?name=hello.txt'
```

- [x] Without `--confirm` it is refused; with it: `deleted album (data deleted; …)`.
- [x] The only line is `20 "repaired":[]`.
- [x] The photos project still has its file.

The last bucket goes, and the storage VM with it:

```bash
ca delete photos --delete-data --confirm
ca vms | grep -c ca-storage
sudo ls /var/lib/cloud-agent/volumes/
```

- [x] `0`, and there is no `ca-storage` volume any more.

---

## 12. MCP (Claude Code)

`cargo build`, then reconnect the MCP server in Claude Code (`/mcp`, or a new session). Ask:

> Give the plain project storage with a limit of 200 MB, and show it.

- [x] It calls `add_storage` (and perhaps `get_storage`) and shows `app-plain-files` with 200 MB.

---

## Clean up

```bash
ca delete plain --delete-data --confirm
ca vms
sudo ls /var/lib/cloud-agent/volumes/
```

- [x] No VMs and no `ca-storage` volume are left.

---

## Already checked before you started

- The automated tests run the whole life of a bucket against a *fake* Garage that follows the rules of
  the real one (a deleted key's id can't be used again, a bucket with files can't be deleted, …).
- The request signing gives the same signatures as the examples in AWS's documentation.
- The real `boto3` reads the injected variables and makes correct links with the example's settings.

The real Garage was not run while building this; checks 2 and 4 were its first real start (2026-12-20),
and they passed.

---

## What we learned from the fixes

Two bugs were fixed around this round. They looked different, but both come from the same mistake:
**one part was still removing a VM while another part already took it for gone.**

### Fix 1: a deleted database came back

Found in check 14 of round 2, fixed just before this round.

```
 you: ca delete docs --delete-data        reconcile (every 30 s)
 ─────────────────────────────────        ──────────────────────
 1. database VM is shutting down
                                          2. "docs-mongo should exist, but
                                              it is missing" → creates it again
 3. delete the volume
    → refused: a VM is using it ✗
```

**Cause:** the control plane's database still said "docs has a database". Reconcile could not tell
*being deleted* from *lost*.

**Fix:** write down the intention **first**, then act. The row gets the status `removing` before the VM
is touched, and reconcile leaves such a row alone.

```
 before:   stop VM ────────────► delete volume ──► delete row
                    ▲ reconcile sees "missing"

 after:    mark "removing" ──► stop VM ──► delete volume ──► delete row
                               ▲ reconcile sees "removing" and does nothing
```

### Fix 2: the storage VM came back without its network

Found in check 10 of this round. After `curl -X DELETE …/vms/ca-storage`, `ca vms` said `running`, but
nothing could reach the VM.

```
 time  old ca-storage (being deleted)        new ca-storage (made by reconcile)
 ────  ────────────────────────────────      ──────────────────────────────────
  1    off the list, name and IP "free"
  2    still shutting down …                 created: fc-tap2, folder, saved details
  3    ended; clean-up deletes
       fc-tap2, folder, saved details ─────► these were the NEW VM's ✗
  4                                          runs, but has no network cable
```

**Cause:** both VMs use the same names on purpose (same name, same IP, same volume). The host agent gave
the names back at step 1, while the old VM still needed them. It is like a hotel that calls a room free
while the guest is still packing: the cleaner then clears out the next guest's things.

**Fix:** the names are given back **last**.

```
 DELETE ─► mark "being removed" ─► shut down ─► delete cable, folder, details ─► take the mark away
           └───────────── name, IP and volume stay reserved ──────────────────┘        │
                                                                                       ▼
           create the same VM again: waits here ······························► starts
```

### The two marks are not the same

| | `removing` (fix 1) | "being removed" (fix 2) |
|---|---|---|
| Who keeps it | control plane, in its database | host agent, in its memory |
| Question it answers | *Should* this VM exist? | Is the old VM *really gone*? |
| Effect | reconcile does **not** create it again | creating it again **waits** a moment |
| How long | until the service's row is deleted | until the clean-up is done |

### Rules we follow from now on

1. **Mark first, then act.** Anything that repairs things by itself must be able to see that something
   is missing on purpose.
2. **Give names back last.** A name, IP or volume is free only when nothing of the old owner is left.
3. **"Running" is not "reachable".** The process ran, but its network was gone. Check the way a user
   would: open the port.
4. **What is started must be finished.** The clean-up runs on its own, so a caller that hangs up can't
   leave it half done.
5. **Bugs like this depend on timing.** Both tests therefore hold the delete open on purpose and look at
   what happens meanwhile. Each was seen to fail without its fix.
6. **Manual checks on real VMs find what fakes can't.** The automated tests passed before both bugs were
   found: the fake host agent removes a VM in no time.

Round 4 uses rules 1 and 2 again: the kill switch marks the databases `stopped` before it stops them,
and a VM's saved details are deleted before the VM is shut down.

---

## Known limits

- **`ca backups` does not include the bucket's files.** One copy of the storage disk would hold every
  project's files and could not bring back just one project.
- **Links work only on this machine** until the proxy of Phase 3. `CA_STORAGE_PUBLIC_URL` is ready for
  it: it changes the address the links are made with.
- **One storage VM per host:** while it is down, no project can read its files.
- The storage disk is 20 GB (it only uses what is filled). The limits of all projects together may be
  more than that. `CA_STORAGE_VOLUME_MIB` makes it larger; the next deploy with a bucket grows it, and
  storage is away for a few seconds.
- Deleting very many files takes a while: they are deleted 1000 at a time.
- A project whose code uses an S3 library gets a bucket on every deploy, also after
  `ca storage NAME remove`.

---

## Summary

- [x] 1. Automated tests and clippy pass
- [x] 2. `garage2` image built
- [x] 3. Seven images, migration 6
- [x] 4. The photo app gets a bucket by itself
- [x] 5. Files survive a redeploy
- [x] 6. Upload in the browser, straight to the bucket
- [x] 7. A link opens one file only
- [x] 8. Projects can't reach each other's files
- [x] 9. The size limit works
- [x] 10. Files survive a crash, a lost VM and a host agent restart
- [x] 11. Removing keeps the files unless asked; the last bucket removes the VM
- [x] 12. MCP: storage from Claude Code
