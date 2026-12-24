#!/bin/sh
# Taste RSI T05 (#145) offline replay: run the whole fatigue test suite, replay the locked HN
# snapshot twice (asserting the same T01 records digest and acceptance checks), and print one
# assertable last line.
#
#   sh experiments/taste/fatigue/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-fatigue-ok tests=N/N refs=3 windows=K exhaustive=false digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
SNAPSHOT="$HERE/snapshots/2026-12-23"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-fatigue-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-fatigue-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_fatigue.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste fatigue tests: )" || true
TESTS_LINE="$(grep '^taste fatigue tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste fatigue tests: ([0-9]+)/\1 passed'; then
  echo "taste-fatigue-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste fatigue tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Replay the locked snapshot twice; both runs must print the same digest and end with the ok line.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$SNAPSHOT" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-fatigue-failed reason=replay" >&2; exit 1; }
import json
import subprocess
import sys

here = sys.argv[1]
snapshot = sys.argv[2]
replay = here + "/replay.py"

runs = []
for _ in range(2):
    proc = subprocess.run([sys.executable, "-B", replay, "--snapshot", snapshot, "--json"], capture_output=True, text=True)
    if proc.returncode != 0:
        print("not ok - replay exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    runs.append(json.loads(proc.stdout))

if runs[0]["t01_records"]["digest"] != runs[1]["t01_records"]["digest"]:
    print("not ok - digest changed across two replays")
    sys.exit(1)
report = runs[0]
if not report.get("ok"):
    print("not ok - acceptance failed: %r" % ([c["name"] for c in report["acceptance"] if not c["ok"]],))
    sys.exit(1)
if report.get("network_calls") != 0 or report.get("model_calls") != 0:
    print("not ok - replay touched network or model")
    sys.exit(1)
if report["window_count"] < 1:
    print("not ok - no search windows replayed")
    sys.exit(1)
# The three acceptance statements must be present and ok.
names = [c["name"] for c in report["acceptance"] if c["ok"]]
for needed in ("acceptance_1_notch_fatigue_is_not_liquid_glass_fatigue",
               "acceptance_2_47807730_and_45690934_keep_different_contexts",
               "acceptance_3_non_exhaustive_43_49_are_leads_not_growth"):
    if needed not in names:
        print("not ok - missing acceptance %s" % needed)
        sys.exit(1)
# Every window is non-exhaustive: leads only, never growth, never generalized.
if not all(w["leads_only"] and not w["may_interpret_as_growth"] and not w["may_generalize_to_public"] for w in report["windows"]):
    print("not ok - a window was treated as growth or population")
    sys.exit(1)
for cid in ("49044238", "47807730", "45690934"):
    r = report["references"][cid]
    print("ok - ref %s object=%s attitude=%s cause=%s rule=%s" % (
        cid, r["object"], r["attitude"], r["cause"], r["rule"]))
print("ok - replay digest=%s windows=%d non_exhaustive=%d" % (
    report["t01_records"]["digest"][:12], report["window_count"], report["non_exhaustive_windows"]))
print("digest=%s" % report["t01_records"]["digest"][:12])
print("windows=%d" % report["window_count"])
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
WINDOWS="$(grep '^windows=' "$REPLAY_OUT" | tail -1 | sed 's/^windows=//')"
if [ -z "$DIGEST_SHORT" ] || [ -z "$WINDOWS" ]; then
  echo "taste-fatigue-failed reason=digest" >&2
  exit 1
fi

echo "taste-fatigue-ok tests=$TESTS_COUNT refs=3 windows=$WINDOWS exhaustive=false digest=$DIGEST_SHORT"
