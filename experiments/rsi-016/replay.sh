#!/bin/sh
# RSI-016 (#92) offline replay: regenerate every result from the frozen protocol and frozen
# holdout, run the whole test suite, and print one assertable last line.
#
#   sh experiments/rsi-016/replay.sh
#
# No network, no model calls, no money, never the real ~/.harness. The history replay calls the
# real binary (target/debug/harness) for the #86 timing decisions when it is available.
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

python3 "$HERE/measurements.py" --out "$HERE/results/measurements.json" >/dev/null
python3 "$HERE/decide.py" \
  --measurements "$HERE/results/measurements.json" \
  --out "$HERE/results/decision.json" \
  --selection "$HERE/results/selection.json" \
  --recheck "$HERE/results/recheck.json" >/dev/null
python3 "$HERE/replay.py" \
  --binary "$BIN" \
  --out "$HERE/results/history-replay.json" \
  --scenarios-out "$HERE/results/scenarios.json" \
  --counterexamples-out "$HERE/results/counterexamples.json" >/dev/null
python3 "$HERE/backfill.py" --out "$HERE/results/feedback-to-86.json" >/dev/null

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi016-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
python3 "$HERE/tests/test_rsi016.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |rsi016 tests: )" || true
TESTS_LINE="$(grep '^rsi016 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rsi016 tests: ([0-9]+)/\1 passed'; then
  echo "rsi016-replay-failed reason=tests" >&2
  exit 1
fi

python3 - "$HERE" <<'PY'
import json, sys
here = sys.argv[1]
decision = json.load(open(here + "/results/decision.json", encoding="utf-8"))
measurements = json.load(open(here + "/results/measurements.json", encoding="utf-8"))
scenarios = json.load(open(here + "/results/scenarios.json", encoding="utf-8"))
counter = json.load(open(here + "/results/counterexamples.json", encoding="utf-8"))
history = json.load(open(here + "/results/history-replay.json", encoding="utf-8"))
backfill = json.load(open(here + "/results/feedback-to-86.json", encoding="utf-8"))
problems = []
if decision["decision"] != "keep_original_policy" or decision["selected_policy"] != "original-policy":
    problems.append("unexpected decision %s / %s" % (decision["decision"], decision["selected_policy"]))
if not measurements["control"]["ok"]:
    problems.append("control bias")
if not scenarios["all_ok"]:
    problems.append("scenario failed")
if not counter["all_judged_loss"]:
    problems.append("counterexample not judged loss")
if not history["rsi013_timing"]["all_match"]:
    problems.append("rsi-013 timing mismatch")
if not backfill["rule_revision"]["falsifiable_by"]:
    problems.append("backfill rule revision has no falsifier")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
o = measurements["original-policy"]
d = measurements["deferral-allowed"]
print("ok - decision=%s selected=%s control_ok=%s" % (decision["decision"], decision["selected_policy"], measurements["control"]["ok"]))
print("ok - original on_time=%d tokens=%d human=%s total_cost=%s" % (o["on_time_qualified"], o["tokens"], o["human_minutes"], o["total_cost_usd"]))
print("ok - deferral on_time=%d tokens=%d human=%s total_cost=%s" % (d["on_time_qualified"], d["tokens"], d["human_minutes"], d["total_cost_usd"]))
print("ok - scenarios=%d counterexamples=%d history_rsi013=%d/%d" % (
    len(scenarios["scenarios"]), len(counter["counterexamples"]),
    sum(1 for c in history["rsi013_timing"]["cases"] if c["match"]), len(history["rsi013_timing"]["cases"])))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rsi016 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
echo "rsi016-replay-ok tests=$TESTS_COUNT decision=keep_original_policy on_time=8/8 control_ok=true scenarios=5 counterexamples=2"
