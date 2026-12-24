#!/bin/sh
# Taste RSI T11 (#151) offline replay: run the whole creation test suite, run the pipeline
# (briefs -> equal-budget blind comparison -> decision) twice and require identical result
# digests, assert the key invariants, and print one assertable last line.
#
#   sh experiments/taste/creation/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# All tasks, preferences, creators, critics and judges are synthetic/simulated.
# Prints: taste-creation-ok tests=N/N tasks=K plain_win_rate=<x> trend_win_rate=<y> mmi=<outcome> decision=<d> judge_blind=true
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/taste-creation-replay.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

export PYTHONDONTWRITEBYTECODE=1

# 1. Whole test suite (prints ok - <name> lines and the summary line). TASTE_CREATION_IN_REPLAY
# stops the replay test inside the suite from invoking this script again.
TASTE_CREATION_IN_REPLAY=1 python3 -B "$HERE/tests/test_creation.py" 2>&1 | tee "$TMP/tests.out" | grep -E "^(ok - |not ok - |taste creation tests: )" || true
TESTS_LINE="$(grep '^taste creation tests: ' "$TMP/tests.out" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste creation tests: ([0-9]+)/\1 passed'; then
  echo "taste-creation-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste creation tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# 2. Two full replays must print the same result digest; assert the invariants.
python3 -B - "$HERE" >"$TMP/replay.out" 2>&1 <<'PY' || { cat "$TMP/replay.out" >&2; echo "taste-creation-failed reason=replay" >&2; exit 1; }
import json
import subprocess
import sys

here = sys.argv[1]
create = here + "/create.py"
seed = "20261224"

runs = []
for _ in range(2):
    proc = subprocess.run([sys.executable, "-B", create, "replay", "--seed", seed, "--json"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        print("not ok - replay exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    runs.append(json.loads(proc.stdout))

c0, c1 = runs[0]["comparison"], runs[1]["comparison"]
if c0["result_digest"] != c1["result_digest"]:
    print("not ok - result digest changed across two replays")
    sys.exit(1)
if not c0["blind_check"]["blind"] or c0["blind_check"]["leaks"]:
    print("not ok - blind check failed: %r" % (c0["blind_check"],))
    sys.exit(1)
if not c0["synthetic"] or not c0["simulated"]:
    print("not ok - comparison is not labelled synthetic/simulated")
    sys.exit(1)
for arm in ("plain", "trend"):
    a = c0["arms"][arm]
    if a["cost"]["caps"] != c0["budget"]["caps"]:
        print("not ok - arm %s caps differ from the declared equal budget" % arm)
        sys.exit(1)
    if not a["cost"]["simulated"] or a["cost"]["totals"]["model_calls"] != 0 or a["cost"]["totals"]["network_calls"] != 0:
        print("not ok - arm %s cost is not simulated offline usage" % arm)
        sys.exit(1)
    if a["n_tasks"] != 9 or a["blind_win_rate"]["n"] != 9:
        print("not ok - arm %s denominator is not all 9 tasks" % arm)
        sys.exit(1)
    if a["constraint_adherence"]["value"] != 1.0:
        print("not ok - arm %s constraint adherence is not 1.0: %r" % (arm, a["constraint_adherence"]["value"]))
        sys.exit(1)
    if a["brand_violations"]:
        print("not ok - arm %s has brand violations" % arm)
        sys.exit(1)
mmi = c0["mmi"]
if mmi["outcome"] != "no_meaningful_gain" or mmi["meaningful_gain"]:
    print("not ok - unexpected MMI outcome: %r" % (mmi["outcome"],))
    sys.exit(1)
decision = runs[0]["decision"]
if decision["decision"] != "keep_plain_no_injection":
    print("not ok - unexpected decision: %r" % (decision["decision"],))
    sys.exit(1)
if decision["auto_adopt"] is not False or decision["owner_decision_required"] is not True:
    print("not ok - decision must never auto-adopt")
    sys.exit(1)
if decision["reasons"][0]["rule"] != "D-NO-GAIN":
    print("not ok - first reason is not D-NO-GAIN: %r" % (decision["reasons"],))
    sys.exit(1)

# 3. The popularity-cannot-override-requirement counterexample, through the CLI.
proc = subprocess.run([sys.executable, "-B", create, "brief", "--task", "t11-mobile-checkout", "--mode", "trend", "--json"],
                      capture_output=True, text=True)
if proc.returncode != 0:
    print("not ok - brief cli exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
    sys.exit(1)
doc = json.loads(proc.stdout)
dropped = doc["brief"]["dropped_variants"]
if [d["name"] for d in dropped] != ["explore"] or not dropped[0].get("violates_explicit_requirement"):
    print("not ok - explore was not dropped as violating the explicit no-glass requirement: %r" % (dropped,))
    sys.exit(1)
if any(v["surface_intent"] in ("glass", "trend_glass") for v in doc["brief"]["variants"]):
    print("not ok - a glass variant survived on a no-glass task")
    sys.exit(1)
if not doc["brief"]["trend_context"]["injected"] or "environment only" not in doc["brief"]["trend_context"]["label"]:
    print("not ok - trend context is not injected with the environment-only label")
    sys.exit(1)
if doc["brief"]["trend_context"]["fatigue_risk"] != "unknown":
    print("not ok - fatigue_risk is not unknown on the glassmorphism judgment")
    sys.exit(1)
print("ok - no-glass task drops explore in trend mode; trend_context injected as environment only fatigue=unknown")
print("ok - equal-budget caps=%s" % json.dumps(c0["budget"]["caps"], sort_keys=True))
print("ok - decision=%s reasons=%s" % (decision["decision"], ",".join(r["rule"] for r in decision["reasons"])))
print("ok - result_digest=%s protocol_sha256=%s" % (c0["result_digest"][:12], c0["protocol_sha256"][:12]))
print("taste-creation-ok tasks=%d plain_win_rate=%.4f trend_win_rate=%.4f mmi=%s decision=%s judge_blind=%s" % (
    len(c0["tasks"]), c0["arms"]["plain"]["blind_win_rate"]["value"], c0["arms"]["trend"]["blind_win_rate"]["value"],
    mmi["outcome"], decision["decision"], str(c0["blind_check"]["blind"]).lower()))
PY

cat "$TMP/replay.out" | grep -E '^(ok - |not ok - |taste-creation-ok )' || true
LAST_LINE="$(grep '^taste-creation-ok ' "$TMP/replay.out" | tail -1 || true)"
if [ -z "$LAST_LINE" ]; then
  echo "taste-creation-failed reason=summary" >&2
  exit 1
fi
printf '%s\n' "$LAST_LINE" | sed -E "s|^taste-creation-ok |taste-creation-ok tests=$TESTS_COUNT |"
