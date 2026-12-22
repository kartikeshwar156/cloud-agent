# Shortcuts for the manual checks. In every terminal: source phase_Tests/helpers.sh
unalias ca db vmssh 2>/dev/null || true # from the round 1 setup
CA_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CA_DATABASE_URL="${CA_DATABASE_URL:-postgres://cloud_agent:devpassword@127.0.0.1:5432/cloud_agent}"

ca() { "$CA_ROOT/target/debug/ca" "$@"; }
db() { psql "$CA_DATABASE_URL" "$@"; }

# vmssh IP 'commands': run commands inside the VM with that address.
vmssh() {
  ssh -i ~/Desktop/FireCracker_Learning/ubuntu-24.04.id_rsa -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR "root@$1" "${@:2}"
}

# dbip PROJECT KIND: the address of a project's database VM, e.g. dbip shop mysql
dbip() {
  ca --format json services "$1" show "$2" | python3 -c 'import json,sys; print(json.load(sys.stdin)["address"].split(":")[0])'
}

# app PROJECT [PATH]: GET a path of the project's running app, e.g. app notes '/add?text=hi'
app() {
  local url
  url="$(ca --format json status "$1" | python3 -c 'import json,sys; d=json.load(sys.stdin).get("deployment"); print(d["internal_url"] if d else "")')"
  [ -n "$url" ] || { echo "$1 is not running"; return 1; }
  curl -s -m 20 "$url${2:-/}" || echo "(no answer; if it was just restarted, try again in a few seconds)"
  echo
}

# lastbackup PROJECT [SOURCE] [REASON]: the id of the newest backup, e.g. lastbackup shop mysql manual
lastbackup() {
  ca --format json backups "$1" | python3 -c '
import json, sys
want = sys.argv[1:]
for b in json.load(sys.stdin):
    if (len(want) < 1 or b["source"] == want[0]) and (len(want) < 2 or b["reason"] == want[1]):
        print(b["id"]); break' "${@:2}"
}

# vmip ID: the address of a VM, e.g. vmip ca-storage
vmip() {
  curl -s localhost:7070/vms | python3 -c 'import json,sys; print(next((v["guest_ip"] for v in json.load(sys.stdin) if v["id"] == sys.argv[1]), ""))' "$1"
}

# appip PROJECT: the address of the project's running app VM
appip() {
  ca --format json status "$1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment"]["vm"]["guest_ip"])'
}

# jsonget NAME: one field of the JSON on stdin, e.g. app photos '/links?name=a' | jsonget upload
jsonget() {
  python3 -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"
}

# probe PROJECT [SECONDS]: asks the app 5 times a second and counts the answers, e.g. probe shop 30
probe() {
  local url ok=0 bad=0 end
  url="$(ca --format json status "$1" | python3 -c 'import json,sys; d=json.load(sys.stdin).get("deployment"); print(d["internal_url"] if d else "")')"
  [ -n "$url" ] || { echo "$1 is not running"; return 1; }
  end=$((SECONDS + ${2:-30}))
  while [ $SECONDS -lt $end ]; do
    if curl -sf -m 2 -o /dev/null "$url/"; then ok=$((ok + 1)); else bad=$((bad + 1)); fi
    sleep 0.2
  done
  echo "$1: $ok answered, $bad failed"
}

# vmlist: one line per VM: name, state, address, process, how often it was booted again
vmlist() {
  curl -s localhost:7070/vms | python3 -c '
import json, sys
for v in json.load(sys.stdin):
    print("%-24s %-11s %-13s pid %-8s restarts %s" % (v["id"], v["state"], v["guest_ip"], v["pid"], v["restarts"]))'
}
