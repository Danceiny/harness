#!/bin/sh
# Hidden acceptance assertions for seed git-read-leaves-the-index-alone.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: the bytes of the checkout's git index across a harness command that only reads
# git, and that the command still did its work. No message text, no machine path, no timing.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-index.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"
GIT="git -c user.name=test -c user.email=test@example.invalid"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && $GIT add -A && $GIT commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
(cd "$ROOT/repo" && $GIT add -A && $GIT commit -q -m "adopted") || exit 2

INDEX="$ROOT/repo/.git/index"
[ -f "$INDEX" ] || { echo "accept: no git index at $INDEX" >&2; exit 2; }
# A tracked file whose recorded stat no longer matches and whose content does: exactly what a
# refresh would write down, and the only case where reading can cost a writer its lock.
touch -d '2001-01-01 00:00:00' "$ROOT/repo/app.txt" 2>/dev/null \
  || touch -t 200101010000 "$ROOT/repo/app.txt" || exit 2
cp "$INDEX" "$ROOT/index.before"

# The command reads git to tell whether the checkout is clean, and records a run of its own.
run prove --label reading -- sh -c 'echo read' > "$ROOT/prove.log" 2>&1
PROVED=$?

# 1. The index is what it was: harness read, and took no lock to write a refreshed one.
if cmp -s "$INDEX" "$ROOT/index.before"; then
  ok "reading the checkout left its git index byte for byte"
else
  bad "reading the checkout left its git index byte for byte" "the index was rewritten"
fi

# 2. The command still did its work: not reading git at all would also leave the index alone.
if [ "$PROVED" -eq 0 ] && [ -n "$(find "$ROOT/state" -type d -name 'E-*' | head -1)" ]; then
  ok "the command still recorded its run"
else
  bad "the command still recorded its run" "exit $PROVED: $(tail -2 "$ROOT/prove.log")"
fi

# 3. A writer in the same checkout still works afterwards, and still sees what changed.
printf 'app changed\n' > "$ROOT/repo/app.txt"
if (cd "$ROOT/repo" && git status --porcelain) | grep -q 'app.txt'; then
  ok "git still reports the changed file"
else
  bad "git still reports the changed file" "status is silent about app.txt"
fi
if (cd "$ROOT/repo" && $GIT add -A && $GIT commit -q -m "a writer's commit"); then
  ok "a commit in the same checkout still succeeds"
else
  bad "a commit in the same checkout still succeeds" "the commit failed"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on reading git without locking the index\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
