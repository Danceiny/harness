#!/bin/sh
# Hidden acceptance assertions for seed triage-task-needs-its-task.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-triage.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/home" "$ROOT/repo" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    HARNESS_SESSION=seed-session LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main \
  && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name seed --id seed-triage > "$ROOT/init.log" 2>&1 \
  || { echo "accept: harness init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
run task new "Add retry to the publish step" --due 3h --dod "a failing publish retries twice" \
  > "$ROOT/task.log" 2>&1 \
  || { echo "accept: harness task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }
TASK=$(run task list 2> /dev/null | sed -n 's/.*\(T-seed-triage-[A-Za-z0-9-]*\).*/\1/p' | head -1)
[ -n "$TASK" ] || { echo "accept: no task id was found: $(run task list 2>&1 | head -3)" >&2; exit 2; }
# The inbox is fed the way a session feeds it: the prompt hook logs what the human asked.
printf '{"prompt":"the publish step fails on a flaky network"}' \
  | run hook prompt --agent claude > "$ROOT/add1.log" 2>&1 \
  || { echo "accept: the prompt hook failed: $(cat "$ROOT/add1.log")" >&2; exit 2; }
run inbox list > "$ROOT/list0.txt" 2>&1
MSG=$(sed -n 's/^\(M-[0-9][0-9]*\) .*flaky network.*$/\1/p' "$ROOT/list0.txt" | head -1)
[ -n "$MSG" ] || { echo "accept: the message is not listed: $(cat "$ROOT/list0.txt")" >&2; exit 2; }

# 1. Filed as work with no work named: refused, and the message stays where it was.
run inbox triage "$MSG" --kind task > "$ROOT/bare.out" 2> "$ROOT/bare.err"
code=$?
if [ "$code" -ne 0 ]; then
  ok "filing a message as work without naming a task is refused"
else
  bad "filing a message as work without naming a task is refused" "exit 0: $(cat "$ROOT/bare.out")"
fi
run inbox list > "$ROOT/list1.txt" 2>&1
if grep -E -q "^$MSG .*\[NEW\]" "$ROOT/list1.txt"; then
  ok "that message is still listed as new afterwards"
else
  bad "that message is still listed as new afterwards" "$(cat "$ROOT/list1.txt")"
fi

# 2. With the task named: accepted, and the message is shown against it.
run inbox triage "$MSG" --kind task --task "$TASK" > "$ROOT/linked.out" 2> "$ROOT/linked.err"
code=$?
if [ "$code" -eq 0 ]; then
  ok "filing the same message as work with a task named succeeds"
else
  bad "filing the same message as work with a task named succeeds" \
    "exit $code: $(cat "$ROOT/linked.out" "$ROOT/linked.err")"
fi
run inbox show "$MSG" > "$ROOT/show.txt" 2>&1
if grep -F -q -- "$TASK" "$ROOT/show.txt" || grep -F -q -- "$TASK" "$ROOT/linked.out"; then
  ok "the message is shown against that task"
else
  bad "the message is shown against that task" "$(cat "$ROOT/show.txt")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on filing a message as work\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
