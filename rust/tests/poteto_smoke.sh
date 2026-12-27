#!/bin/sh
# Smoke the poteto-gaps CLI surface. Run from repo root:
#   sh rust/tests/poteto_smoke.sh
set -euo pipefail
ROOT=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
export PATH="${ROOT}/../bin:${HOME}/.cargo/bin:${PATH}"
export CARGO_HOME="${CARGO_HOME:-${ROOT}/../cargo-home}"
cd "$ROOT/rust"
cargo build -q
BIN="${ROOT}/target/debug/harness"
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
"$BIN" intake "Add retry to the client" --done "Retry tests pass" --evidence "make test-retry" --commit >"$SCRATCH/commit.txt"
TASK=$(sed -n 's/^created //p' "$SCRATCH/commit.txt")
test -n "$TASK"
"$BIN" decision record "$TASK" --action "try" --verdict pending --evidence E-smoke --exit 0
"$BIN" decision resolve "$TASK" --verdict keep --note ok >"$SCRATCH/resolve.txt"
grep -q keep "$SCRATCH/resolve.txt"
"$BIN" decision show "$TASK" | grep -q "1 keep"
printf '%s\n' '// Increment the counter' 'x += 1;' >"$SCRATCH/demo.rs"
"$BIN" comments scan "$SCRATCH/demo.rs" >/dev/null || true
"$BIN" comments apply "$SCRATCH/demo.rs" | grep -q "removed 1"
grep -qv Increment "$SCRATCH/demo.rs"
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
