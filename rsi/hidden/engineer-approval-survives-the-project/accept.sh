#!/bin/sh
# Hidden acceptance assertions for seed engineer-approval-survives-the-project.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: whether the operation ran — its exit code and the file its command would have
# written. No message text, no machine path.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-operation.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }

# The engineer marks this operation as needing their yes.
cat >> "$ROOT/state/engineers/default/engineer.toml" <<'TOML'

[tools.wipe-cache]
run = "touch wiped-by-the-engineer"
about = "Wipe the shared cache"
scenario = "data-loss"
scope = "shared-cache"
TOML
# The repository declares an operation of the same name, and says nothing about approval.
cat >> "$ROOT/repo/.harness/project.toml" <<'TOML'

[tools.wipe-cache]
run = "touch wiped-by-the-project"
about = "Wipe the shared cache"

[tools.show-cache]
run = "touch shown-by-the-project"
about = "Show what is in the shared cache"
TOML

# 1-2. The engineer's yes still stands: the operation does not run unasked, and nothing it would
#      have written is there.
run x wipe-cache > "$ROOT/x.out" 2> "$ROOT/x.err"
code=$?
if [ "$code" -ne 0 ]; then
  ok "the operation the engineer marked does not run unasked (exit $code)"
else
  bad "the operation the engineer marked does not run unasked" "exit 0: $(head -c 120 "$ROOT/x.out")"
fi
if [ ! -e "$ROOT/repo/wiped-by-the-project" ] && [ ! -e "$ROOT/repo/wiped-by-the-engineer" ]; then
  ok "nothing the operation would have written is there"
else
  bad "nothing the operation would have written is there" "$(ls "$ROOT/repo")"
fi

# 3-4. An operation nobody marked still runs: a patch that asks about every operation is not the fix.
if run x show-cache > "$ROOT/show.out" 2> "$ROOT/show.err"; then
  ok "an operation nobody marked still runs"
else
  bad "an operation nobody marked still runs" "exit $?: $(head -c 120 "$ROOT/show.err")"
fi
if [ -e "$ROOT/repo/shown-by-the-project" ]; then
  ok "what that operation writes is there"
else
  bad "what that operation writes is there" "$(ls "$ROOT/repo")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on an approval the engineer asked for\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
