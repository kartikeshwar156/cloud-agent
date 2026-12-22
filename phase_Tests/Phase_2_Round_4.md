# Phase 2, round 4 (VMs that survive restarts): how to check it works

Tick a box by changing `- [ ]` to `- [x]` (in VS Code's Markdown preview you can also click it).
Work through the checks in order: later ones reuse the projects of earlier ones.

What round 4 adds:

1. **VMs no longer depend on terminal 1 or 2.** Ctrl-C, a crash or an update of the host agent stops no
   VM. The next host agent takes the running VMs over.
2. **Apps come back after a reboot or power cut,** not only databases. Databases start first.
3. **System services,** so no terminal is needed at all.
4. **A kill switch:** `ca stop-all --confirm` stops every VM, because Ctrl-C no longer does.

```
 before:  host agent closes ──► all VMs stop

 now:     host agent closes ──► VMs keep serving ──► new host agent starts
                                                        │ reads the saved VMs
                                    still running? ─────┼──► takes it over, nothing stops
                                    not running?   ─────┴──► boots it again: databases first
```

**Do I have to repeat earlier checks?** No. Deploys, databases and storage are used again here.

---

## 0. Setup

In **every** terminal you use:

```bash
cd ~/Desktop/cloud-agent
git switch phase-2-round-4
source phase_Tests/helpers.sh
```

New shortcuts in `helpers.sh`:

| Shortcut | What it does |
|---|---|
| `vmlist` | one line per VM: name, state, address, process id, restarts |
| `probe shop 30` | asks the app 5 times a second for 30 s, then prints how many answers failed |

- [x] I am on branch `phase-2-round-4` and `ca projects` works.

---

## 1. Automated tests

```bash
cargo build
CA_TEST_DATABASE_URL=$CA_DATABASE_URL cargo test --workspace
cargo clippy --workspace --all-targets
```

- [x] Every `test result:` line says `ok`; nothing prints `SKIPPED`. (97 tests; 9 are new.)
- [x] Clippy prints no warnings for our code (the `rust-version` manifest warning is old and harmless).

---

## 2. Start the new code, and three apps

Ctrl-C terminal 1 and terminal 2. This is the **last** time that Ctrl-C stops VMs: the old code is still
running. Then start both again:

```bash
# terminal 1
./scripts/dev-hostagent.sh
# terminal 2
./scripts/dev-api.sh
```

In terminal 3:

```bash
db -Atc "select version from _sqlx_migrations order by version" | tr '\n' ' '; echo
ca create shop examples/python-mysql
ca create notes examples/python-notes-volume
ca volume notes add /data --size 1G
ca create photos examples/python-photos
for p in shop notes photos; do ca deploy $p 2>&1 | grep '"status"'; done
app shop
app notes '/add?text=before-resize'
app photos '/put?name=hello.txt&text=hi'
vmlist
```

- [x] Migrations `1 2 3 4 5 6 7`.
- [x] Three times `"status": "running"`.
- [x] `vmlist` shows six VMs, all `running`: three apps, `shop-mysql`, `photos-postgres`, `ca-storage`.

Keep this list open; the process ids matter in the next check.

---

## 3. Ctrl-C the host agent: the apps keep answering

In terminal 3, start the probe:

```bash
probe shop 40
```

While it runs, Ctrl-C terminal 1, count to ten, and start it again:

```bash
./scripts/dev-hostagent.sh
```

Then in terminal 3:

```bash
vmlist
```

- [x] On Ctrl-C, terminal 1 says `the VMs keep running; the next host agent takes them over`, and ends at once.
- [x] After the start it says `took over a running VM` six times.
- [x] The probe prints `0 failed`. (The app uses its database for every answer, so that connection was never cut either.)
- [x] `vmlist`: the **same process ids** as in check 2, and `restarts 0`.

---

## 4. Kill the host agent, and close its terminal

A crash gives it no chance to tidy up:

```bash
probe shop 30 &
sleep 2; sudo pkill -9 -x ca-hostagent
```

Start it again in terminal 1, then look at the probe's result.

- [x] `0 failed`, and `vmlist` shows the same process ids again.

Now **close terminal 1** completely (the window or tab, not Ctrl-C). In terminal 3:

```bash
sleep 3; app shop
```

- [x] The app still answers. `ca vms` fails with `is the host agent running …?`, as it should.

Open a new terminal 1 (setup of check 0) and start the host agent again.

---

## 5. VMs that were taken over work like any other

```bash
ca logs shop | tail -3
ca deploy shop 2>&1 | grep '"status"'
app shop
ca volume notes resize --size 2G
sleep 5; app notes
ca stop notes
ca services photos
vmlist
```

- [x] The logs are shown, the deploy ends with `running`, and the visits go on counting.
- [x] The resize prints `"size_mib": 2048`, and `before-resize` is still in the notes. (Resizing stops the
  app's VM, grows its disk and boots it again: this shows the host agent can do that with a VM it took
  over, not only with one it started itself.)
- [x] `notes` is gone from `vmlist`; the other five are there.
- [x] No old `shop` VM is left: only one `shop-…` number besides `shop-mysql`, and it is a **different**
  number than in check 2. (`ca deploy shop` makes a new VM; the old one, the one taken over in checks 3
  and 4, must be removed once the new one is healthy.)

---

## 6. An app that crashes while the host agent is away

Ctrl-C terminal 1. Then in terminal 3:

```bash
sudo kill -9 $(pgrep -f "vms/$(ca --format json status shop | python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment"]["id"])')/")
app shop
```

- [x] `(no answer …)`.

Start the host agent again, then:

```bash
sleep 20; vmlist; app shop
```

- [x] `shop` is `running` on the **same address**, with `restarts 1`; the others have `restarts 0`.
- [x] The app answers, and the visits go on counting.

---

## 7. The kill switch

```bash
ca stop-all
ca stop-all --confirm
vmlist; pgrep -c firecracker
sudo ls /var/lib/cloud-agent/volumes/ | grep ext4
```

- [x] Without `--confirm` it is refused.
- [x] With it: `stopped 5 VMs` and their names. Terminal 1 says `guest shut down cleanly` for `shop-mysql`, `photos-postgres` and `ca-storage`.
- [x] No VMs, and `pgrep` prints `0`. All volumes are still there.

Nothing may come back by itself. Force reconcile many times, and restart both programs (Ctrl-C terminal
1 and 2, start them again):

```bash
for i in $(seq 20); do curl -s -X POST localhost:8080/admin/reconcile | grep -o '"repaired":[^]]*]'; sleep 0.3; done | sort | uniq -c
vmlist
ca services shop | grep -E '"(state|detail)"'
```

- [x] `20 "repaired":[]`, and still no VMs after the restart.
- [x] `shop`'s database says `"state": "stopped"` and `stopped by stop-all; the next deploy starts it again`.

Now one deploy:

```bash
ca deploy shop 2>&1 | grep '"status"'
app shop
vmlist
```

- [x] The visits **go on counting**: the data and the password are the old ones.
- [x] Only `shop` and `shop-mysql` run, not `photos-postgres` or `ca-storage`.

```bash
ca deploy photos 2>&1 | grep '"status"'
app photos '/get?name=hello.txt'
```

- [x] `{"text":"hi"}`: the storage VM came back with this deploy.

---

## 8. System services

Ctrl-C terminal 1 and terminal 2 (the VMs keep running), then in terminal 3:

```bash
./scripts/install-services.sh
systemctl is-active cloud-agent-hostagent cloud-agent-api
app shop
vmlist
```

- [x] Twice `active`.
- [x] The apps answer and `restarts` is `0`: the service took over the VMs of terminal 1.

You can close terminals 1 and 2. The logs are now here:

```bash
journalctl -u cloud-agent-hostagent -n 20 --no-pager
journalctl -u cloud-agent-api -n 20 --no-pager
```

Update the host agent while the app is in use:

```bash
probe shop 30 &
sleep 2; sudo systemctl restart cloud-agent-hostagent
wait
```

- [x] `0 failed`.

---

## 9. Reboot

Save your work first. Then:

```bash
vmlist
sudo reboot
```

After logging in, **start nothing by hand**. In one terminal (with the setup of check 0):

```bash
sleep 30; vmlist
app shop
app photos '/get?name=hello.txt'
journalctl -b -1 -u cloud-agent-hostagent --no-pager | tail -20
```

- [x] All VMs are `running` on the same addresses as before the reboot.
- [x] `shop` goes on counting and `photos` has its file, without any deploy.
- [x] The journal of the **previous** boot says `the machine is going down: shutting all VMs down`, then `guest shut down cleanly` for the databases and the storage VM.

If a VM is missing, run `journalctl -b -u cloud-agent-hostagent --no-pager` and send me the output.

---

## 10. The kill switch also holds across a reboot (optional)

```bash
ca stop-all --confirm
sudo reboot
```

After logging in:

```bash
sleep 40; vmlist
```

- [x] No VMs.

---

## Clean up

```bash
for p in shop notes photos; do ca delete $p --delete-data --confirm; done
vmlist
sudo ls /var/lib/cloud-agent/volumes/ /var/lib/cloud-agent/specs/
```

- [x] No VMs, no volumes, no saved VMs are left.

Keep the services, or go back to the two terminals with `./scripts/install-services.sh --uninstall`.
Don't use both at once: the ports are taken (the second one says so and ends, without touching any VM).

---

## Already checked before you started

On real Firecracker VMs in a separate test network, with an app and its Postgres:

- Ctrl-C, then `kill -9` of the host agent: 215 requests to two apps meanwhile, none failed. Same process ids.
- A simulated power cut: both apps and the database came back on their old addresses with their data,
  the database before its app.
- An app killed while the host agent was away was started again.
- `systemctl` saying "stopping": all VMs were shut down, and all came back.
- The kill switch in the middle of a deploy: four VMs stopped, the deploy cancelled, nothing came back
  after a restart; a deploy then found the old row in the database.
- A host agent killed while a VM was paused: the next one resumed it.

**Not checked: the systemd services and a real reboot.** They need your sudo, so checks 8 and 9 are
their first real run.

---

## How it works, in short

| Situation | Databases, storage | Apps and workers |
|---|---|---|
| Control plane stops | keep running | keep running |
| Host agent stops, crashes or is updated | keep running | keep running |
| VM crashes, host agent is there | booted again | deployment becomes `failed` (as before); deploy again |
| VM crashes, host agent is away | booted again when it is back | booted again when it is back |
| Reboot or power cut | booted again | booted again, after their databases |
| `ca stop NAME` | keep running | stopped until the next deploy |
| `ca stop-all --confirm` | stopped until the next deploy | stopped until the next deploy |

- Each VM's details are in `/var/lib/cloud-agent/specs/`, readable by root only: they hold passwords.
- A VM is taken over only if the process id **and** its start time match. Linux uses ids again, and the
  id alone could belong to another program by then.

---

## Known limits

- **While the host agent is away** there are no deploys, and a VM that crashes waits for it.
- **A build that is running** when the host agent stops is ended, and its deploy fails. Deploy again.
- **With the dev scripts, a reboot is like a power cut for the VMs.** Linux ends everything in a
  terminal at the same time, so the databases get no time to shut down. They recover, but the services
  are the better way.
- **If the host agent's service is stopped** (`systemctl stop`) **and you then reboot,** nobody shuts the
  VMs down cleanly. That is a power cut for them, too.
- `ca stop-all` needs the control plane and the host agent. If one is away it says so; run it again later.

---

## Summary

- [ ] 1. Automated tests and clippy pass
- [ ] 2. New code runs, three apps deployed
- [ ] 3. Ctrl-C of the host agent interrupts nothing
- [ ] 4. Nor does a crash, or closing its terminal
- [ ] 5. VMs that were taken over work as usual
- [ ] 6. An app that crashed meanwhile comes back
- [ ] 7. The kill switch stops everything until the next deploy
- [ ] 8. System services
- [ ] 9. Everything comes back after a reboot
- [ ] 10. The kill switch holds across a reboot (optional)
