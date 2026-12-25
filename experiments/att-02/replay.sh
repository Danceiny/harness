#!/bin/sh
# ATT-02 (#156) offline replay: run the decision-window test suite, the per-item vs batch
# comparison on the pinned synthetic streams, and the one-step rollback back to per-item, then
# print one assertable last line. Everything is deterministic, offline and modelled: no network,
# no notification, no approval, never the real ~/.harness, no Rust product code.
#
#   sh experiments/att-02/replay.sh
#
# The last line is `att02-replay-ok tests=N/N scenarios=K reduction=<pct> missed=<n>
# urgent_latency_s=<x> urgent_latency_mean_s=<y> rollback_ok=true`; every number is in modelled
# minutes (seconds on the last line), not a measurement of any person's day.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
if [ -x "$BIN" ]; then
  export HARNESS_BIN="$BIN"
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/att02-tests.XXXXXX")"
JSON_OUT="$(mktemp "${TMPDIR:-/tmp}/att02-replay.XXXXXX")"
ROLLBACK_OUT="$(mktemp "${TMPDIR:-/tmp}/att02-rollback.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$JSON_OUT" "$ROLLBACK_OUT"' EXIT

python3 -B "$HERE/tests/test_att02.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |att02 tests: )" || true
TESTS_LINE="$(grep '^att02 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'att02 tests: ([0-9]+)/\1 passed'; then
  echo "att02-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi

python3 -B "$HERE/replay.py" --json > "$JSON_OUT"
if ! python3 -B "$HERE/replay.py" --rollback > "$ROLLBACK_OUT"; then
  echo "att02-replay-failed reason=rollback" >&2
  cat "$ROLLBACK_OUT" >&2 || true
  exit 1
fi

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*att02 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"
FINAL="$(python3 - "$JSON_OUT" "$ROLLBACK_OUT" "$TESTS_COUNT" <<'PY'
import json
import sys

summary = json.load(open(sys.argv[1], encoding="utf-8"))
rollback = json.load(open(sys.argv[2], encoding="utf-8"))
tests = sys.argv[3]
problems = []
if not rollback.get("ok"):
    problems.append("rollback did not restore per_item with the original metrics")
if not rollback.get("matches_original_policy"):
    problems.append("after rollback the metrics differ from the original policy")
if not rollback.get("matches_replay"):
    problems.append("the rollback run does not match the committed replay")
if summary["missed"] != 0:
    problems.append("newly missed or omitted items: %s" % summary["missed"])
if summary["reduction"] < 30:
    problems.append("interruption reduction below the 30%% target: %s" % summary["reduction"])
if not summary["verdict_met"]:
    problems.append("the pre-registered gate is not met on the pinned streams")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - rollback: batch -> per_item restores the original policy: interruptions %d -> %d -> %d, "
      "missed %d -> %d -> %d (modelled)" % (
          rollback["before"]["interruptions"], rollback["batched"]["interruptions"],
          rollback["after_rollback"]["interruptions"],
          rollback["before"]["missed_deadlines"], rollback["batched"]["missed_deadlines"],
          rollback["after_rollback"]["missed_deadlines"]))
print("ok - replay: %d streams, interruption cut %.1f%%, newly missed or omitted %d, "
      "worst urgent latency %ds under batch (%ds per item), mixed_day mean %ds (modelled)" % (
          summary["scenarios"], summary["reduction"], summary["missed"],
          summary["urgent_latency_s"], summary["urgent_latency_per_item_s"],
          summary["urgent_latency_mean_s"]))
print("att02-replay-ok tests=%s scenarios=%d reduction=%s missed=%d urgent_latency_s=%d "
      "urgent_latency_mean_s=%d rollback_ok=%s" % (
          tests, summary["scenarios"], summary["reduction"], summary["missed"],
          summary["urgent_latency_s"], summary["urgent_latency_mean_s"],
          "true" if rollback.get("ok") else "false"))
PY
)" || {
  echo "att02-replay-failed reason=assertions" >&2
  exit 1
}

printf '%s\n' "$FINAL"
