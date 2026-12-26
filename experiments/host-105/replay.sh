#!/bin/sh
# HOST-105 (#105) offline replay: run the test suite and the measurement, then print one
# assertable last line. Local fixtures only: no network, no model calls, never the real ~/.harness.
#
#   sh experiments/host-105/replay.sh
#
# Prints one assertable last line: `host105-replay-ok ...`.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ -x "$BIN" ]; then
  export HARNESS_BIN="$BIN"
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/host105-tests.XXXXXX")"
MEASURE_OUT="$(mktemp "${TMPDIR:-/tmp}/host105-measure.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$MEASURE_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 "$HERE/tests/test_host105.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |host105 tests: )" || true
TESTS_LINE="$(grep '^host105 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'host105 tests: ([0-9]+)/\1 passed'; then
  echo "host105-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi

PYTHONDONTWRITEBYTECODE=1 python3 "$HERE/measure.py" > "$MEASURE_OUT"
python3 - "$MEASURE_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
print("ok - missed runs: %d real executions; avoided: %d runs (%d joined in flight, %d cached hits)" % (
    report["misses"], report["avoided_runs"], report["joined"], report["hits"]))
print("ok - hand-checked p95 fixture: 20 samples 1..20 -> p95 %.1fs (rank 19), n=%d, avoided_s %.1fs" % (
    report["p95_s"], report["n"], report["avoided_s"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*host105 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
METRICS="$(python3 - "$MEASURE_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
print("misses=%s hits=%s joined=%s p95=%.1f avoided_s=%.1f" % (
    report["misses"], report["hits"], report["joined"],
    report["p95_s"], report["avoided_s"]))
PY
)"
echo "host105-replay-ok tests=$TESTS_COUNT $METRICS"
