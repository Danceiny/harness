#!/bin/sh
# Smoke the poteto-gaps CLI surface. Run from repo root:
#   sh rust/tests/poteto_smoke.sh
# With HARNESS_BIN=<path to a built harness> it uses that binary and builds nothing; `make verify` runs it
# this way, through `rust/tests/poteto_smoke.rs`, so the gate checks the binary it just built.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
export PATH="${ROOT}/../bin:${HOME}/.cargo/bin:${PATH}"
if [ -n "${HARNESS_BIN:-}" ] && [ -x "${HARNESS_BIN}" ]; then
    BIN="$HARNESS_BIN"
else
    export CARGO_HOME="${CARGO_HOME:-${ROOT}/../cargo-home}"
    (cd "$ROOT/rust" && cargo build -q)
    BIN="${ROOT}/target/debug/harness"
fi
SCRATCH=$(mktemp -d "${TMPDIR:-/tmp}/poteto-smoke.XXXXXX")
cleanup() { rm -rf "$SCRATCH"; }
trap cleanup EXIT
export HARNESS_HOME="$SCRATCH/home"
mkdir -p "$SCRATCH/work"
cd "$SCRATCH/work"
git init -q -b main
git -c user.name=test -c user.email=test@example.invalid commit -q --allow-empty -m init

"$BIN" intake "Add retry to the client" --done "Retry tests pass" --evidence "make test-retry" --due 2h >"$SCRATCH/intake.txt"
grep -q "Playbook: coding" "$SCRATCH/intake.txt"
HARNESS_SESSION=author "$BIN" intake "Add retry to the client" --done "Retry tests pass" --evidence "make test-retry" --commit >"$SCRATCH/commit.txt"
TASK=$(sed -n 's/^created //p' "$SCRATCH/commit.txt")
test -n "$TASK"
"$BIN" decision record "$TASK" --action "try" --verdict pending --evidence E-smoke --exit 0
"$BIN" decision resolve "$TASK" --verdict keep --note ok >"$SCRATCH/resolve.txt"
grep -q keep "$SCRATCH/resolve.txt"
"$BIN" decision show "$TASK" | grep -q "1 keep"
# Comments: the author's own session may not apply the deletion; another session records the removed text.
# stdin is /dev/null and the human channel is empty, so the run is an agent session whichever terminal
# started the script.
printf '%s\n' '// Increment the counter' 'counter += 1;' >"$SCRATCH/demo.rs"
HARNESS_HUMAN_CHANNEL= HARNESS_SESSION=author "$BIN" comments scan "$SCRATCH/demo.rs" </dev/null >/dev/null || true
if HARNESS_HUMAN_CHANNEL= HARNESS_SESSION=author "$BIN" comments apply "$SCRATCH/demo.rs" </dev/null >/dev/null 2>&1; then
    echo "comments apply must refuse the session that wrote the comments" >&2
    exit 1
fi
HARNESS_HUMAN_CHANNEL= HARNESS_SESSION=reviewer "$BIN" comments apply "$SCRATCH/demo.rs" </dev/null | grep -q "removed 1"
grep -qv Increment "$SCRATCH/demo.rs"
HARNESS_HUMAN_CHANNEL= HARNESS_SESSION=reviewer "$BIN" comments report </dev/null | grep -q "deleted 1"
"$BIN" formal init smoke-q
test -f .harness/formal/smoke-q/smoke_q.tla
test -f .harness/formal/smoke-q/smoke_q_broken.tla
test -f .harness/formal/smoke-q/smoke_q.cfg
# RSI adapter: candidate + local evidence ids
EV="$HARNESS_HOME/engineers/default/evidence"
mkdir -p "$EV" "$SCRATCH/cand"
printf '%s\n' '{}' >"$EV/ev_bad.json"
printf '%s\n' '{}' >"$EV/ev_good.json"
cat >"$SCRATCH/cand/manifest.json" <<'JSON'
{"schema":"harness.rsi.candidate/v0","id":"cand_smoke","host":"gear","hypothesis":"smoke","targets":["playbook:intake"],"bad_evidence":["ev_bad"],"good_evidence":["ev_good"]}
JSON
"$BIN" rsi check "$SCRATCH/cand" | grep -q cand_smoke
"$BIN" loopx --help 2>&1 | grep -q status
"$BIN" rsi --help 2>&1 | grep -q check
echo "poteto smoke ok ($TASK)"
