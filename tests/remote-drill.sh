#!/usr/bin/env bash
# A change on another machine for real: an sshd in a container that is thrown away, one release that works, one that fails
# and is rolled back, and one whose connection is cut half-way. The hooks are asked before and told after every command, as
# an agent tool does; the "human" is a test channel of a scratch home. Needs docker, ssh and python3. Not part of
# `make verify`.
set -euo pipefail
image=${DRILL_IMAGE:-linuxserver/openssh-server:latest}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
box=harness-drill-$$
cleanup() { docker rm -f "$box" >/dev/null 2>&1 || true; rm -rf "$work"; }
trap cleanup EXIT
(cd "$root/rust" && cargo build -q)
harness=$root/target/debug/harness
real_ssh=$(command -v ssh)
fail() { echo "FAIL $*"; exit 1; }
ok() { echo "ok   $*"; }

mkdir -p "$work/home" "$work/bin" "$work/repo/.harness"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
docker run -d --rm --name "$box" -e PUBLIC_KEY="$(cat "$work/key.pub")" -e USER_NAME=deploy -p 127.0.0.1::2222 "$image" >/dev/null
port=$(docker port "$box" 2222/tcp | head -1 | sed 's/.*://')
cat > "$work/config" <<C
Host prod-drill
  HostName 127.0.0.1
  Port $port
  User deploy
  IdentityFile $work/key
  UserKnownHostsFile $work/known
  StrictHostKeyChecking accept-new
  LogLevel ERROR
C
printf '#!/bin/sh\nexec %s -F %s "$@"\n' "$real_ssh" "$work/config" > "$work/bin/ssh"
chmod +x "$work/bin/ssh"
export PATH="$work/bin:$root/target/debug:$PATH"
for _ in $(seq 60); do ssh prod-drill true 2>/dev/null && break; sleep 0.5; done
ssh prod-drill 'mkdir -p app/current app/v2 app/v3; for v in 2 3; do echo $v > app/v$v/version; done; echo 1 > app/current/version
  printf "exit 0\n" > app/v2/check; printf "echo the API does not answer; exit 1\n" > app/v3/check'

cd "$work/repo"
me=(env "HOME=$work/home" "HARNESS_HOME=$work/engineer" CLAUDECODE=1)
"${me[@]}" git init -q
printf '[project]\nname = "drill"\n' > .harness/project.toml
"${me[@]}" "$harness" task new "Release the API" --dod "released" >/dev/null
printf '\n[auth]\nchannels = ["test"]\n' >> "$(echo "$work"/engineer/engineers/*)/engineer.toml"
hook() { # event, command, error
  python3 -I -c 'import json,sys; e,c,x,d=sys.argv[1:]; p={"session_id":"S1","tool_name":"Bash","tool_use_id":"T1","cwd":d,"tool_input":{"command":c}}
p.update({"error":x} if e.endswith("failure") else {}); print(json.dumps(p))' "$1" "$2" "${3:-}" "$PWD" |
    "${me[@]}" "$harness" hook "$1" --agent claude 2>&1 || true
}
run_id() { sed -n 's/.*(\(E-[^)]*\)).*/\1/p' <<< "$1" | tail -1; }
approved() { # command, look, impact, rollback: asks as an agent does and answers as the human
  local said id seen
  said=$(hook pre-tool "$1")
  grep -q 'changes another machine: prod-drill' <<< "$said" || fail "not asked: $said"
  id=$(sed -n 's/^Request \(R-[^ ]*\).*/\1/p' <<< "$said" | head -1)
  seen=$("${me[@]}" harness prove -- ssh prod-drill "$2")
  "${me[@]}" harness auth plan "$id" --impact "$3" --rollback "$4" --rehearsal "$(run_id "$seen")" > "$work/asked" || true
  grep -q 'Host: prod-drill' "$work/asked" && grep -q 'Rehearsal: ' "$work/asked" || fail "$(cat "$work/asked")"
  env -i "PATH=$PATH" "HOME=$work/home" "HARNESS_HOME=$work/engineer" HARNESS_HUMAN_CHANNEL=test "$harness" auth approve "$id" >/dev/null
  [ -z "$(hook pre-tool "$1")" ] || fail "approved, and still not let through"
}
version() { ssh prod-drill 'cat app/current/version'; }

[ -z "$(hook pre-tool "ssh prod-drill 'cat app/current/version'")" ] || fail "looking asked"
ok "looking at the machine asks nothing"

change='mv app/current app/v1 && mv app/v2 app/current && sh app/current/check'
approved "ssh prod-drill '$change'" 'ls app; cat app/v2/version; sh app/v2/check' 'Version 2 replaces 1' 'mv app/current app/v2; mv app/v1 app/current'
"${me[@]}" harness prove -- ssh prod-drill "$change" > "$work/out" || fail "$(cat "$work/out")"
[ "$(version)" = 2 ] || fail "version 2 is not in place"
good=$(run_id "$(cat "$work/out")")
ok "a release was rehearsed, approved and run: $good"

change='mv app/current app/v2 && mv app/v3 app/current && sh app/current/check'
back='mv app/current app/v3 && mv app/v2 app/current'
approved "ssh prod-drill '$change'" 'ls app; cat app/v3/version' 'Version 3 replaces 2' "$back"
if "${me[@]}" harness prove -- ssh prod-drill "$change" > "$work/out"; then fail "the broken release passed"; fi
grep -q 'FAIL(1)' "$work/out" && [ "$(version)" = 3 ] || fail "$(cat "$work/out")"
bad=$(run_id "$(cat "$work/out")")
approved "ssh prod-drill '$back'" 'ls app; cat app/v2/version' 'Version 2 comes back' 'mv app/current app/v2; mv app/v3 app/current'
"${me[@]}" harness prove -- ssh prod-drill "$back" > "$work/out" || fail "$(cat "$work/out")"
[ "$(version)" = 2 ] || fail "not rolled back"
undone=$(run_id "$(cat "$work/out")")
ok "a release failed ($bad) and was rolled back ($undone)"

# Another kind of change: three yeses to `mv` on this host made a standing grant by now.
change='rm -r app/v1 && sleep 20'
approved "ssh prod-drill '$change'" 'ls app/v1' 'Version 1 goes for good' 'copy version 1 from its build'
"${me[@]}" harness prove -- ssh prod-drill "$change" > "$work/out" & cut=$!
for _ in $(seq 40); do ssh prod-drill 'test ! -d app/v1' && break; sleep 0.25; done
docker exec "$box" pkill -f 'sshd.*deploy' || true
if wait "$cut"; then fail "the connection was not cut"; fi
grep -q 'RESULT UNKNOWN(255)' "$work/out" || fail "$(cat "$work/out")"
hook post-tool-failure "ssh prod-drill '$change'" "Exit code 255" | grep -q 'Result unknown on prod-drill' || fail "the agent was not told"
hook pre-tool "ssh prod-drill '$change'" | grep -q 'is unknown' || fail "it could have run again"
"${me[@]}" harness prove -- ssh prod-drill 'ls app' > "$work/out"
! grep -q '^v1$' "$work/out" || fail "$(cat "$work/out")"
hook pre-tool "ssh prod-drill '$change'" | grep -q 'ran before, result unknown' || fail "the second question hides the first run"
ok "a cut connection left the result unknown until somebody looked"

docker rm -f "$box" >/dev/null
for id in "$good" "$bad" "$undone"; do "${me[@]}" harness evidence show "$id" > "$work/out" || true; grep -q "$id" "$work/out" || fail "$id is gone"; done
ok "the machine is gone and the evidence is here"
