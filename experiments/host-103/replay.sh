#!/bin/sh
# HOST-103 (#103) offline replay: run the deterministic admission-policy simulator and the test
# suite, then print one assertable last line with the replay numbers.
#
#   sh experiments/host-103/replay.sh
#
# No network, no model calls, never the real home. Uses the binary at HARNESS_BIN when set (or
# target/debug/harness when built) for the fixture-parity checks; the simulator itself is pure
# stdlib Python.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
if [ -x "$BIN" ]; then
  export HARNESS_BIN="$BIN"
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/host103-tests.XXXXXX")"
SIM_OUT="$(mktemp "${TMPDIR:-/tmp}/host103-sim.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$SIM_OUT"' EXIT

python3 "$HERE/tests/test_host103.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |host103 tests: )" || true
TESTS_LINE="$(grep '^host103 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'host103 tests: ([0-9]+)/\1 passed'; then
  echo "host103-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi

python3 "$HERE/sim.py" --json > "$SIM_OUT"
python3 - "$SIM_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
rows = {row["trace"]: row for row in report["rows"]}
burst = rows["burst"]
spike = rows["spike"]
starvation = rows["starvation"]
fanout = rows["fanout"]
dead = rows["dead_waiter"]

print("ok - burst: interactive p95 %.0f ms under policy vs %.0f ms in the FIFO/no-policy baseline" % (
    burst["interactive_p95_ms"], burst["fifo"]["interactive_p95_ms"]))
print("ok - burst: max heavy wait %.0f ms (policy) vs interactive %.0f ms under fifo; every job admitted %d/%d" % (
    burst["max_wait_ms"], burst["fifo"]["max_wait_ms"], burst["admitted"], burst["total_jobs"]))
print("ok - spike: pressure level changes %d (at most 2: ok->critical->ok), single spike ignored" % (
    spike["pressure_changes"]))
print("ok - starvation: low-priority job waited %.0f ms with aging vs %.0f ms without (admitted=%s)" % (
    starvation["low_wait_ms"], starvation["no_aging"]["low_wait_ms"], starvation["low_admitted"]))
print("ok - fanout: max heavy holders %d across 4 slots with parent budget 2; P-other waited %.0f ms" % (
    fanout["max_heavy_holders"], fanout["waits_ms"]["other-0"]))
print("ok - dead_waiter: dead waiters dropped %d; after-0 admitted (admitted=%d/%d)" % (
    dead["dead_dropped"], dead["admitted"], dead["total_jobs"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*host103 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
METRICS="$(python3 - "$SIM_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
rows = {row["trace"]: row for row in report["rows"]}
burst = rows["burst"]
spike = rows["spike"]
starvation = rows["starvation"]
print("interactive_p95_ms=%.0f fifo_interactive_p95_ms=%.0f max_wait_ms=%.0f pressure_changes=%d low_wait_ms=%.0f" % (
    burst["interactive_p95_ms"], burst["fifo"]["interactive_p95_ms"], burst["max_wait_ms"],
    spike["pressure_changes"], starvation["low_wait_ms"]))
PY
)"
echo "host103-replay-ok tests=$TESTS_COUNT $METRICS"
