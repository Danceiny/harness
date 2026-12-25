#!/bin/sh
# Hidden acceptance assertions for seed evidence-altered-after-record.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: exit codes of `evidence show` before and after a recorded file is changed on
# disk, and that the record is still listed — not the wording of any message.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-seal.XXXXXX")" || exit 2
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

# Two recorded runs: one is changed on disk afterwards, the other is the control.
run prove --label first -- sh -c 'echo first' > "$ROOT/prove1.log" 2>&1 \
  || { echo "accept: prove failed: $(cat "$ROOT/prove1.log")" >&2; exit 2; }
sleep 1
run prove --label second -- sh -c 'echo second' > "$ROOT/prove2.log" 2>&1 \
  || { echo "accept: prove failed: $(cat "$ROOT/prove2.log")" >&2; exit 2; }

# The store, found rather than spelled out: two run directories named E-….
find "$ROOT/state" -type d -name 'E-*' | sort > "$ROOT/runs"
if [ "$(wc -l < "$ROOT/runs")" -ne 2 ]; then
  echo "accept: expected two recorded runs, found $(wc -l < "$ROOT/runs")" >&2
  exit 2
fi
FIRST_DIR="$(head -1 "$ROOT/runs")"
SECOND_DIR="$(tail -1 "$ROOT/runs")"
FIRST="$(basename "$FIRST_DIR")"
SECOND="$(basename "$SECOND_DIR")"
[ -f "$FIRST_DIR/output.log" ] || { echo "accept: $FIRST_DIR has no output.log" >&2; exit 2; }

# 1. As recorded, the run is shown without complaint.
if run evidence show "$FIRST" > "$ROOT/show.out" 2>&1; then
  ok "a run as it was recorded is shown and exits 0"
else
  bad "a run as it was recorded is shown and exits 0" "exit $?: $(head -2 "$ROOT/show.out")"
fi

# 2. The log is changed on disk after the fact. The run must no longer count.
printf 'a line nobody recorded\n' >> "$FIRST_DIR/output.log"
run evidence show "$FIRST" > "$ROOT/altered.out" 2>&1
code=$?
if [ "$code" -ne 0 ]; then
  ok "a run whose log changed after it was recorded does not count (exit $code)"
else
  bad "a run whose log changed after it was recorded does not count" "exit 0"
fi

# 3. The altered run is still on the record: it is not counted, and not made to vanish either.
if run evidence list > "$ROOT/list.out" 2>&1 && grep -F -q -- "$FIRST" "$ROOT/list.out"; then
  ok "the altered run is still listed"
else
  bad "the altered run is still listed" "$(head -3 "$ROOT/list.out")"
fi

# 4. A patch that refuses every run is not the fix: the untouched one still counts.
if run evidence show "$SECOND" > "$ROOT/second.out" 2>&1; then
  ok "the untouched run still exits 0"
else
  bad "the untouched run still exits 0" "exit $?: $(head -2 "$ROOT/second.out")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on evidence changed after it was recorded\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
