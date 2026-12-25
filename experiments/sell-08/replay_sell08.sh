#!/bin/sh
# SELL-08 offline trial-window replay (issue #89): regenerate the synthetic sample in a scratch
# directory, check it is byte-identical to the committed sample, run the engine tests, run the
# batch decisions over every sample (five requests, three closed windows), check the idempotent
# queue holds one entry, and — when a built harness binary is given or found — replay
# samples/timing.json through `harness evolve queue --timing` (RSI-013, issue #86).
#
# Offline only: no network, no publishing, no customer contact, no telemetry, no money. The
# harness CLI runs in a scratch HOME/HARNESS_HOME of its own; nothing touches the real ~/.harness.
#
# Usage:
#   sh experiments/sell-08/replay_sell08.sh [--out DIR] [--results DIR] [--bin PATH] [--upstream fixture|real]
#
# --out       scratch directory (default: a mktemp directory); the committed sample is never modified
# --results   where results are written (default: <out>/results). Pass
#             `--results experiments/sell-08/results --upstream real` to refresh the committed copy.
# --bin       harness binary for the timing replay (default: <repo>/target/debug/harness if built
#             with `evolve queue --timing`; otherwise the timing step is reported as skipped)
# --upstream  fixture (default): check the upstream-change rule against a fixture repository built
#             offline in a temporary directory (git only; this checkout's .git is never touched).
#             real: check the declared commit against this checkout's history; in a shallow clone
#             that fetches the commit (and, if needed, the history) from the checkout's origin.
#
# Exit 0 when every step passes and the expected decisions hold; 1 otherwise.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
OUT=""
RESULTS=""
BIN=""
UPSTREAM="fixture"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --results) RESULTS="$2"; shift 2 ;;
    --bin) BIN="$2"; shift 2 ;;
    --upstream) UPSTREAM="$2"; shift 2 ;;
    *) echo "replay_sell08: unknown argument $1" >&2; exit 2 ;;
  esac
done
case "$UPSTREAM" in
  fixture|real) ;;
  *) echo "replay_sell08: --upstream must be fixture or real, got $UPSTREAM" >&2; exit 2 ;;
esac
if [ -z "$OUT" ]; then OUT="$(mktemp -d "${TMPDIR:-/tmp}/sell08-replay.XXXXXX")"; fi
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"
if [ -z "$RESULTS" ]; then RESULTS="$OUT/results"; fi
case "$RESULTS" in
  /*) ;;
  *) RESULTS="$(pwd -P)/$RESULTS" ;;
esac
mkdir -p "$RESULTS"

echo "# SELL-08 replay (synthetic data only; no publishing, no customer contact, no telemetry, no money)"

# 1. Regenerate the synthetic sample in scratch and compare with the committed one.
python3 "$HERE/samples/make_sample.py" --out "$OUT/samples" >/dev/null
for name in schedule.json timing.json \
            requests/same-need-slack.json requests/same-need-urgent.json \
            requests/counter-message.json requests/counter-no-demand.json requests/counter-builder.json \
            outcomes/same-need-urgent-missed.json outcomes/same-need-slack-on-time.json outcomes/same-need-slack-unknown.json; do
  if ! cmp -s "$OUT/samples/$name" "$HERE/samples/$name"; then
    echo "replay_sell08: regenerated $name differs from the committed sample" >&2
    exit 1
  fi
done
echo "step=sample_regenerated identical=yes files=10"

# 2. The engine tests (contract, unknown money, same-need pair, counterexamples, timezone and
#    boundaries, enqueue dedupe, close missed/on_time/unknown, the RSI-014 deferral record); the
#    upstream rule is checked against an offline fixture there, whatever --upstream says.
if [ -n "$BIN" ]; then
  SELL08_BIN="$BIN" python3 "$HERE/test_sell08.py" > "$OUT/tests.log" 2>&1 || {
    cat "$OUT/tests.log" >&2
    echo "replay_sell08: test_sell08.py failed" >&2
    exit 1
  }
else
  python3 "$HERE/test_sell08.py" > "$OUT/tests.log" 2>&1 || {
    cat "$OUT/tests.log" >&2
    echo "replay_sell08: test_sell08.py failed" >&2
    exit 1
  }
fi
TESTS_LINE="$(grep '^trial-window tests:' "$OUT/tests.log" | tail -1)"
echo "step=tests $TESTS_LINE"

# 3. Pick the harness binary for the RSI-013 timing replay, when one is available.
TIMING="skipped"
if [ -z "$BIN" ] && [ -x "$REPO/target/debug/harness" ]; then
  if "$REPO/target/debug/harness" evolve queue --help 2>/dev/null | grep -q -- '--timing'; then
    BIN="$REPO/target/debug/harness"
  fi
fi
BATCH_ARGS="--samples $HERE/samples --results $RESULTS --upstream $UPSTREAM"
if [ -n "$BIN" ]; then
  if "$BIN" evolve queue --help 2>/dev/null | grep -q -- '--timing'; then
    BATCH_ARGS="$BATCH_ARGS --bin $BIN"
    TIMING="requested"
  else
    echo "replay_sell08: $BIN has no 'evolve queue --timing'; timing step skipped" >&2
  fi
fi

# 4. The batch decisions over every sample (writes deterministic results).
# shellcheck disable=SC2086
python3 "$HERE/trial_window.py" batch $BATCH_ARGS > "$OUT/batch.log"
echo "step=batch $(cat "$OUT/batch.log")"

# 5. Assert the replay summary and print the assertable last line.
python3 - "$RESULTS" "$TIMING" "$UPSTREAM" <<'PY'
import json, os, sys
results, timing_state, upstream = sys.argv[1], sys.argv[2], sys.argv[3]
overview = json.load(open(os.path.join(results, "overview.json"), encoding="utf-8"))
problems = []
if overview.get("ok") is not True:
    problems.extend(overview.get("problems", []) or ["overview.ok is not true"])
d = overview["decisions"]
expected = {
    "same-need-slack": "defer_full_build",
    "same-need-urgent": "schedule_small_trial",
    "counter-message": "change_the_explanation_first",
    "counter-no-demand": "stop_expansion",
    "counter-builder": "hand_to_builder",
}
for name, want in expected.items():
    if d.get(name) != want:
        problems.append("decision %s: got %r want %r" % (name, d.get(name), want))
if overview["queue"]["entry_count"] != 1 or not overview["queue"]["queued_once"]:
    problems.append("queue must hold exactly one entry")
o = overview["outcomes"]
missed = o["same-need-urgent-missed"]
if missed["result"] != "missed" or missed["changed_next_schedule"] is not True:
    problems.append("missed outcome must change the next schedule")
if missed["observed_wait_loss"] != 13860 or missed["matches_prediction"] is not True:
    problems.append("missed waiting loss must equal the expected 13860 minutes")
if o["same-need-slack-on-time"]["result"] != "on_time" or o["same-need-slack-on-time"]["changed_next_schedule"]:
    problems.append("on_time outcome must not change the schedule")
if o["same-need-slack-unknown"]["result"] != "unknown" or o["same-need-slack-unknown"]["changed_next_schedule"]:
    problems.append("unknown outcome must not change the schedule")
if timing_state == "requested":
    timing = json.load(open(os.path.join(results, "timing.json"), encoding="utf-8"))
    got = {row["id"]: row["decision"] for row in timing["decisions"]}
    want = {
        "external:trial-window:opp-parallel-verify-wait:slack": "wait",
        "external:trial-window:opp-parallel-verify-wait:urgent": "now",
        "external:trial-window:opp-parallel-verify-wait:no-demand": "stop",
        "external:trial-window:opp-parallel-verify-wait:builder": "now",
        "external:trial-window:opp-parallel-verify-wait:understanding-gap": "owner_review",
        "external:trial-window:opp-parallel-verify-wait:unknown-cost": "owner_review",
    }
    for case_id, decision in want.items():
        if got.get(case_id) != decision:
            problems.append("timing %s: got %r want %r" % (case_id, got.get(case_id), decision))
    timing_summary = "timing=6/6"
else:
    timing_summary = "timing=skipped"
if problems:
    print("sell08-replay-failed problems=%s" % "; ".join(problems))
    sys.exit(1)
print("sell08-replay-ok as_of=%s decisions=slack:%s,urgent:%s,message:%s,no-demand:%s,builder:%s queue=%s entries=%d outcomes=missed:%s/on_time:%s/unknown:%s wait_minutes_if_missed=%d %s upstream=%s" % (
    overview["as_of"],
    d["same-need-slack"], d["same-need-urgent"], d["counter-message"], d["counter-no-demand"], d["counter-builder"],
    overview["queue"]["id"], overview["queue"]["entry_count"],
    missed["decision_after"],
    o["same-need-slack-on-time"]["decision_after"],
    o["same-need-slack-unknown"]["decision_after"],
    missed["expected_wait_loss_minutes_if_missed"],
    timing_summary,
    upstream,
))
PY
