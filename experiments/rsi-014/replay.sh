#!/bin/sh
# RSI-014 (#88) offline replay: run the whole test suite and replay every sample world with a
# fixed clock. No network, no model calls, no wall clock, never the real ~/.harness.
#
#   sh experiments/rsi-014/replay.sh
#
# Prints one assertable last line: `rsi014-replay-ok ...`.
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

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi014-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
python3 "$HERE/tests/test_deferral.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |rsi014 tests: )" || true
TESTS_LINE="$(grep '^rsi014 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rsi014 tests: ([0-9]+)/\1 passed'; then
  echo "rsi014-replay-failed reason=tests" >&2
  exit 1
fi

python3 - "$HERE" <<'PY'
import json
import os
import subprocess
import sys

here = sys.argv[1]
engine = os.path.join(here, "engine.py")
samples = os.path.join(here, "samples")

expected = {
    "scenario-delivery-48h.json": {
        "outcomes": ["recheck_due_immediately", "recheck_no_change", "duplicate", "expired_overdue", "duplicate", "expired_fallback"],
        "state": "expired_fallback",
        "tasks": 1,
        "reviews": 1,
    },
    "scenario-restart-at-30h.json": {
        "outcomes": ["recheck_due_immediately", "recheck_no_change", "restart_expired_overdue", "duplicate"],
        "state": "expired_overdue",
        "tasks": 1,
        "overdue_by_seconds": 21600,
    },
    "scenario-window-and-unknown-effort.json": {
        "outcomes": [],
        "states": {"D-rsi014-window": "strategic_wait", "D-rsi014-unknown": "strategic_wait", "D-rsi014-open": "strategic_wait"},
        "latest_start": {
            "D-rsi014-window": "2026-12-24T12:00:00Z",
            "D-rsi014-unknown": None,
            "D-rsi014-open": None,
        },
        "effort_pending": {"D-rsi014-unknown": "owner_estimate"},
    },
    "scenario-pause-auth-wait.json": {
        "outcomes": ["manual_pause", "awaiting_authorization", "resumed", "authorization_granted", "recheck_no_change", "expired_overdue", "expired_overdue", "expired_overdue", "replanned", "recheck_due"],
        "states": {"D-rsi014-separate": "recheck_due", "D-rsi014-quota": "expired_overdue"},
        "extensions": {"D-rsi014-separate": 1},
    },
    "scenario-missing-items.json": {
        "outcomes": ["refused"],
        "refused": {"D-rsi014-missing": True},
        "tasks": 0,
    },
}

names = sorted(n for n in os.listdir(samples) if n.endswith(".json"))
problems = []
reported = []
for name in names:
    proc = subprocess.run(
        [sys.executable, engine, "replay", "--world", os.path.join(samples, name)],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        problems.append("%s: engine exited %d: %s" % (name, proc.returncode, proc.stderr.strip()))
        continue
    doc = json.loads(proc.stdout)
    want = expected.get(name)
    if want is None:
        problems.append("%s: no expected outcome in replay.sh" % name)
        continue
    got_outcomes = [row["outcome"] for row in doc["decisions"]]
    if got_outcomes != want["outcomes"]:
        problems.append("%s: outcomes %r != %r" % (name, got_outcomes, want["outcomes"]))
    by_id = {row["deferral_id"]: row for row in doc["deferrals"]}
    if "state" in want:
        got_state = doc["deferrals"][0]["state"]
        if got_state != want["state"]:
            problems.append("%s: state %r != %r" % (name, got_state, want["state"]))
    if "states" in want:
        for did, state in want["states"].items():
            got = by_id.get(did, {}).get("state")
            if got != state:
                problems.append("%s/%s: state %r != %r" % (name, did, got, state))
    if "tasks" in want and len(doc["tasks"]) != want["tasks"]:
        problems.append("%s: tasks %d != %d" % (name, len(doc["tasks"]), want["tasks"]))
    if "refused" in want:
        for did, flag in want["refused"].items():
            if bool(by_id.get(did, {}).get("refused")) != flag:
                problems.append("%s/%s: refused mismatch" % (name, did))
    if "reviews" in want:
        got = doc["deferrals"][0]["reviews_used"]
        if got != want["reviews"]:
            problems.append("%s: reviews %r != %r" % (name, got, want["reviews"]))
    if "overdue_by_seconds" in want:
        got = doc["deferrals"][0]["overdue_by_seconds"]
        if got != want["overdue_by_seconds"]:
            problems.append("%s: overdue_by_seconds %r != %r" % (name, got, want["overdue_by_seconds"]))
    if "latest_start" in want:
        for did, value in want["latest_start"].items():
            got = by_id.get(did, {}).get("schedule", {}).get("latest_start_at")
            if got != value:
                problems.append("%s/%s: latest_start %r != %r" % (name, did, got, value))
    if "effort_pending" in want:
        for did, value in want["effort_pending"].items():
            got = by_id.get(did, {}).get("schedule", {}).get("effort_pending")
            if got != value:
                problems.append("%s/%s: effort_pending %r != %r" % (name, did, got, value))
    if "extensions" in want:
        for did, value in want["extensions"].items():
            got = by_id.get(did, {}).get("extensions")
            if got != value:
                problems.append("%s/%s: extensions %r != %r" % (name, did, got, value))
    reported.append(name)
    print("ok - replay %s: %d event(s), %d task(s)" % (name, len(doc["decisions"]), len(doc["tasks"])))

if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("samples=%d" % len(reported))
PY

python3 - "$HERE" <<'PY'
import json
import os
import subprocess
import sys

here = sys.argv[1]
schedule = subprocess.run(
    [sys.executable, os.path.join(here, "clock.py"), "schedule",
     "--record", os.path.join(here, "samples", "scenario-delivery-48h.json")],
    capture_output=True, text=True,
)
assert schedule.returncode == 0, schedule.stderr
sched = json.loads(schedule.stdout)["schedule"]
assert sched["latest_start_at"] == "2026-12-23T00:00:00Z", sched["latest_start_at"]
assert sched["review_bound_at"] == "2026-12-23T00:00:00Z", sched["review_bound_at"]
assert sched["planned_review_at"] == "2026-12-23T00:00:00Z", sched["planned_review_at"]
schema = json.load(open(os.path.join(here, "schema.json"), encoding="utf-8"))
table = json.load(open(os.path.join(here, "transitions.json"), encoding="utf-8"))
assert schema["$id"] == "harness.rsi014.deferral/v1", schema.get("$id")
assert table["schema"] == "harness.rsi014.transitions/v1", table.get("schema")
print("ok - schedule latest_start=%s planned_review=%s" % (sched["latest_start_at"], sched["planned_review_at"]))
print("schema=%s transitions=%d" % (schema["$id"], len(table["transitions"])))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rsi014 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
echo "rsi014-replay-ok tests=$TESTS_COUNT samples=5"
