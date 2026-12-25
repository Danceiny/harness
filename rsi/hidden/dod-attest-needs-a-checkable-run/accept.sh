#!/bin/sh
# Hidden acceptance assertions for seed dod-attest-needs-a-checkable-run.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: exit codes of `dod attest`, and whether the item is still open afterwards —
# shown by the fact that attesting it again with a real run still succeeds. No message text.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-attest.XXXXXX")" || exit 2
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
refused() {  # refused NAME -- <argv…>
  name="$1"; shift; shift
  run "$@" > "$ROOT/out" 2>&1
  code=$?
  if [ "$code" -ne 0 ]; then ok "$name is refused (exit $code)"
  else bad "$name is refused" "exit 0: $(head -2 "$ROOT/out")"; fi
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
run task new "do the thing" --due 2026-12-31T00:00:00Z --dod "the thing works" > "$ROOT/task.log" 2>&1 \
  || { echo "accept: task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }

# 1-2. An agent's word, and a link nobody can replay, are not evidence.
refused "an item attested with words alone" -- dod attest D1 --evidence "looks good to me"
refused "an item attested with a link alone" -- dod attest D1 --evidence "https://example.invalid/report"

# 3. A run that passed is evidence: the item closes on it. This also shows the refusals above left
#    the item open, since an item already closed could not be closed by this.
run prove --label check -- sh -c 'echo checked' > "$ROOT/prove.log" 2>&1 \
  || { echo "accept: prove failed: $(cat "$ROOT/prove.log")" >&2; exit 2; }
RUN="$(find "$ROOT/state" -type d -name 'E-*' | head -1)"
[ -n "$RUN" ] || { echo "accept: prove recorded no run" >&2; exit 2; }
if run dod attest D1 --evidence "$(basename "$RUN")" > "$ROOT/attest.out" 2>&1; then
  ok "the item closes on a run that passed, so it was still open"
else
  bad "the item closes on a run that passed, so it was still open" "exit $?: $(head -2 "$ROOT/attest.out")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on evidence nobody can check\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
