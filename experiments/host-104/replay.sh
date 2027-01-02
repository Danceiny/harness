#!/bin/sh
# HOST-104 (#104) offline replay: run the whole test suite and the measured benchmark with
# local fixtures only. No network, no npm/pnpm, no model calls, never the real ~/.harness.
#
#   sh experiments/host-104/replay.sh
#
# Prints one assertable last line: `host104-replay-ok ...`.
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

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/host104-tests.XXXXXX")"
BENCH_OUT="$(mktemp "${TMPDIR:-/tmp}/host104-bench.XXXXXX")"
# Fixtures start in their own session. A killed replay must still stop the ones
# this checkout started; other checkouts keep their own fixture paths.
stop_replay_fixtures() {
  pids=$(pgrep -f "$HERE/fixtures/" 2>/dev/null || true)
  [ -n "$pids" ] || return 0
  for pid in $pids; do
    pgid=$(ps -o pgid= -p "$pid" 2>/dev/null | tr -d ' ')
    [ -n "$pgid" ] || continue
    kill -TERM "-$pgid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
  done
}
cleanup_replay() {
  stop_replay_fixtures
  rm -f "$TESTS_OUT" "$BENCH_OUT"
}
trap cleanup_replay EXIT
trap 'exit 130' HUP INT TERM

python3 "$HERE/tests/test_host104.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |host104 tests: )" || true
TESTS_LINE="$(grep '^host104 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'host104 tests: ([0-9]+)/\1 passed'; then
  echo "host104-replay-failed reason=tests" >&2
  cat "$TESTS_OUT" >&2
  exit 1
fi

python3 "$HERE/bench.py" --json --rounds 3 > "$BENCH_OUT"
python3 - "$BENCH_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
build = report["measured"]["build"]
idle = report["measured"]["idle_processes"]
crash = report["measured"]["crashed_reclaim"]
print("ok - measured build: cold %.3fs warm %.3fs speedup %.1fx (misses=%d hits=%d)" % (
    build["cold_median_seconds"], build["warm_median_seconds"], build["speedup_median"],
    build["misses"], build["hits"]))
if idle.get("kind") == "measured":
    print("ok - measured idle processes: %d before -> %d after (leases %d -> %d)" % (
        idle["processes_before"], idle["processes_after"], idle["leases_before"], idle["leases_after"]))
else:
    print("unknown - idle processes: %s" % idle.get("why", ""))
print("ok - measured crashed owner: listeners %d -> %d after crash -> %d after gc" % (
    crash["listening_before_crash"], crash["listening_after_crash"], crash["listening_after_gc"]))
for row in report["simulated"]:
    if row.get("value", 1) is None:
        print("unknown - simulated: %s (%s)" % (row["what"], row.get("why", "")))
    else:
        print("simulated - %s: cold %.2fs warm %.2fs speedup %.1fx" % (
            row["what"], row["cold_seconds"], row["warm_seconds"], row["speedup"]))
for row in report["unknown"]:
    print("unknown - %s: %s" % (row["what"], row["why"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*host104 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
METRICS="$(python3 - "$BENCH_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
build = report["measured"]["build"]
idle = report["measured"]["idle_processes"]
crash = report["measured"]["crashed_reclaim"]
parts = [
    "cold_s=%.3f" % build["cold_median_seconds"],
    "warm_s=%.3f" % build["warm_median_seconds"],
    "idle_before=%s" % (idle["processes_before"] if idle.get("kind") == "measured" else "unknown"),
    "idle_after=%s" % (idle["processes_after"] if idle.get("kind") == "measured" else "unknown"),
    "unclaimed_listeners=%s" % crash["unclaimed_listeners"],
]
print(" ".join(parts))
PY
)"
echo "host104-replay-ok tests=$TESTS_COUNT $METRICS"
