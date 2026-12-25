#!/bin/sh
# Hidden acceptance assertions for seed core-change-owes-its-call-chain.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: which items the Definition of Done holds (by their ids in the JSON it prints),
# whether the item is settled, and the exit code of the command that draws the table. No prose.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-chain.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo/src/trade" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
# Which item ids the Definition of Done holds, one per line.
items() { run dod check --json --no-run 2>/dev/null | tr ',' '\n' | sed -n 's/.*"id"[[:space:]]*:[[:space:]]*"\([a-z-]*\)".*/\1/p'; }

printf 'package trade\n' > "$ROOT/repo/src/trade/service.go"
printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
printf '\n[core]\npath = ["src/trade/**/*.go"]\n' >> "$ROOT/repo/.harness/project.toml"
run task new "change the trade service" --due 2026-12-31T00:00:00Z --dod "it works" > "$ROOT/task.log" 2>&1 \
  || { echo "accept: task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }
# Nothing under a core path has changed yet: a call chain is owed by a change, not by every task.
items > "$ROOT/before"
grep -q . "$ROOT/before" || { echo "accept: dod check printed no items" >&2; exit 2; }
if grep -x -q 'chain' "$ROOT/before"; then
  bad "a task that changed nothing core owes no call chain" "it is already owed"
else
  ok "a task that changed nothing core owes no call chain"
fi

# A change under a path the project calls core.
printf 'package trade\n// one more call\n' > "$ROOT/repo/src/trade/service.go"

items > "$ROOT/items"
grep -q . "$ROOT/items" || { echo "accept: dod check printed no items" >&2; exit 2; }

# 1. The Definition of Done owes a call chain for this change.
if grep -x -q 'chain' "$ROOT/items"; then
  ok "the Definition of Done holds a call-chain item"
else
  bad "the Definition of Done holds a call-chain item" "$(tr '\n' ' ' < "$ROOT/items")"
fi

# 2. Nothing has drawn it yet, so the item is not settled: the task cannot be closed.
if run done > "$ROOT/done.out" 2>&1; then
  bad "the task does not close while the call chain is owed" "exit 0"
else
  ok "the task does not close while the call chain is owed (exit $?)"
fi

# 3. The command that draws the table says there is none to draw, rather than drawing an empty one.
run chain > "$ROOT/chain.out" 2> "$ROOT/chain.err"
code=$?
if [ "$code" -ne 0 ]; then
  ok "drawing the table with nothing recorded exits non-zero (exit $code)"
else
  bad "drawing the table with nothing recorded exits non-zero" "exit 0: $(head -c 120 "$ROOT/chain.out")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the call chain a core change owes\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
