#!/bin/sh
# Hidden acceptance assertions for seed hooks-unadopted-directory-quiet.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-unadopted.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/home" "$ROOT/adopted" "$ROOT/plain" "$ROOT/user/nowhere"
TITLE="Add retry to the publish step"
PROVE="a failing publish retries twice"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {  # run <directory> <args...>
  where="$1"; shift
  (cd "$where" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    HARNESS_SESSION=seed-session LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

for where in adopted plain; do
  printf 'app\n' > "$ROOT/$where/app.txt"
  (cd "$ROOT/$where" && git init -q -b main \
    && git -c user.name=test -c user.email=test@example.invalid add -A \
    && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
done
run "$ROOT" setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run "$ROOT/adopted" init --name seed --id seed-adopted > "$ROOT/init.log" 2>&1 \
  || { echo "accept: harness init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
run "$ROOT/adopted" task new "$TITLE" --due 3h --dod "$PROVE" > "$ROOT/task.log" 2>&1 \
  || { echo "accept: harness task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }

# 1. The adopted checkout: the hook does put this checkout's work in front of the agent.
printf '{"source":"startup"}\n' | run "$ROOT/adopted" hook session-start --agent claude \
  > "$ROOT/adopted.out" 2> "$ROOT/adopted.err"
if grep -F -q -- "$TITLE" "$ROOT/adopted.out" && grep -F -q -- "$PROVE" "$ROOT/adopted.out"; then
  ok "in the adopted checkout the session hook names the task and what is still to prove"
else
  bad "in the adopted checkout the session hook names the task and what is still to prove" \
    "$(cat "$ROOT/adopted.out" "$ROOT/adopted.err")"
  echo "accept: the hook says nothing even where it should, so the other checkout proves nothing" >&2
  exit 2
fi

# 2. A checkout that adopted nothing: another project's work is none of its business.
printf '{"source":"startup"}\n' | run "$ROOT/plain" hook session-start --agent claude \
  > "$ROOT/plain.out" 2> "$ROOT/plain.err"
if grep -F -q -- "$TITLE" "$ROOT/plain.out"; then
  bad "the session hook never names that task in a checkout that adopted nothing" "$(cat "$ROOT/plain.out")"
else
  ok "the session hook never names that task in a checkout that adopted nothing"
fi
if grep -F -q -- "$PROVE" "$ROOT/plain.out"; then
  bad "the session hook never names what is still to prove there" "$(cat "$ROOT/plain.out")"
else
  ok "the session hook never names what is still to prove there"
fi
printed=$(grep -c . "$ROOT/plain.out" || true)
if [ "$printed" -le 1 ]; then
  ok "the session hook prints no more than one line there ($printed)"
else
  bad "the session hook prints no more than one line there" "$printed line(s): $(cat "$ROOT/plain.out")"
fi

# 3. And the stop hook lets such a session end.
printf '{}\n' | run "$ROOT/plain" hook stop --agent claude > "$ROOT/stop.out" 2> "$ROOT/stop.err"
code=$?
if [ "$code" -eq 0 ] && ! grep -F -q -- "$TITLE" "$ROOT/stop.out"; then
  ok "the stop hook lets the session end there"
else
  bad "the stop hook lets the session end there" "exit $code: $(cat "$ROOT/stop.out" "$ROOT/stop.err")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on a directory that adopted nothing\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
