#!/bin/sh
# Taste RSI T12 (#152) offline replay: run the whole backtest test suite, run the report twice
# (asserting identical digests), check the locked ledger hash, the lookahead refusal and the
# amendment path, and print one assertable last line.
#
#   sh experiments/taste/backtest/replay.sh
#
# No network, no model calls, no money, no wall clock (now is a fixed argument), never the real ~/.harness.
# Prints: taste-backtest-ok tests=N/N predictions=K due=L labeled=M unknown=U not_due=N brier=<x> decision=<...>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-backtest-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-backtest-replay.XXXXXX")"
AMEND_DIR="$(mktemp -d "${TMPDIR:-/tmp}/taste-backtest-amend.XXXXXX")"
trap 'rm -rf "$AMEND_DIR"; rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

NOW="2026-12-24T15:00:00Z"

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_backtest.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste backtest tests: )" || true
TESTS_LINE="$(grep '^taste backtest tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste backtest tests: ([0-9]+)/\1 passed'; then
  echo "taste-backtest-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste backtest tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Replay twice; both runs must print the same result digest and the assertable last line.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$NOW" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-backtest-failed reason=replay" >&2; exit 1; }
import json
import os
import shutil
import subprocess
import sys
import tempfile

here, now = sys.argv[1], sys.argv[2]
script = os.path.join(here, "backtest.py")
ledger = os.path.join(here, "predictions.json")
observations = os.path.join(here, "observations.json")
labels = os.path.join(here, "labels")

runs = []
for _ in range(2):
    proc = subprocess.run([sys.executable, "-B", script, "report", "--now", now, "--json"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        print("not ok - report exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    runs.append(proc.stdout)

if runs[0] != runs[1]:
    print("not ok - report output changed across two runs")
    sys.exit(1)
rep = json.loads(runs[0])
result, decision, cal, sv = rep["result"], rep["decision"], rep["calibration"], rep["sources"]

# locked files: ledger hash, protocol hash
led = json.load(open(ledger, encoding="utf-8"))
if result["ledger_sha256"] != led["ledger_sha256"]:
    print("not ok - ledger_sha256 mismatch in result")
    sys.exit(1)
proto = json.load(open(os.path.join(here, "backtest_protocol.json"), encoding="utf-8"))
if result["protocol_sha256"] != proto["backtest_protocol_sha256"]:
    print("not ok - protocol_sha256 mismatch in result")
    sys.exit(1)

# coverage / counts
c = result["counts"]
if c["total"] != 10 or c["due"] != 7 or c["labeled_real"] != 4 or c["unknown_no_label"] != 3 or c["not_due"] != 3:
    print("not ok - unexpected counts %r" % (c,))
    sys.exit(1)
if c["labeled_real_independent_blind"] != 0 or c["labeled_real_observed_measurement"] != 4:
    print("not ok - unexpected label kinds %r" % (c,))
    sys.exit(1)

# Brier of prediction vs baselines
agg = result["aggregates"]["all_scored"]
if abs(agg["prediction"]["brier"] - 0.138125) > 1e-6:
    print("not ok - unexpected prediction brier %r" % (agg["prediction"]["brier"],))
    sys.exit(1)
if agg["constant"]["brier"] != 0.0 or agg["constant"]["n"] != 4:
    print("not ok - unexpected constant baseline %r" % (agg["constant"],))
    sys.exit(1)
if agg["trend_extrapolation"]["n"] != 2 or abs(agg["trend_extrapolation"]["brier"] - 1.0) > 1e-9:
    print("not ok - unexpected trend_extrapolation baseline %r" % (agg["trend_extrapolation"],))
    sys.exit(1)
if agg["paired"]["n"] != 2 or abs(agg["paired"]["prediction"] - 0.2) > 1e-9:
    print("not ok - unexpected paired aggregate %r" % (agg["paired"],))
    sys.exit(1)

# calibration error
if abs(cal["ece"] - 0.3375) > 1e-6 or abs(cal["mce"] - 0.6) > 1e-6:
    print("not ok - unexpected calibration ece=%r mce=%r" % (cal["ece"], cal["mce"]))
    sys.exit(1)
if abs(cal["brier_decomposition"]["sum_check"] - cal["brier"]) > 1e-6:
    print("not ok - Brier decomposition does not add up")
    sys.exit(1)

# leave-one-source-out marginal value and low_value sources
low = sv["low_value_sources"]
if low != ["chrome-csspopularity", "chrome-status-timeline-508"]:
    print("not ok - unexpected low_value_sources %r" % (low,))
    sys.exit(1)
rows = {r["source"]: r for r in sv["sources"]}
for sid in ("github-search", "npm-search", "wordpress-themes"):
    if rows[sid]["marginal_value"]["zero_marginal_value"]:
        print("not ok - %s should carry marginal value" % sid)
        sys.exit(1)
    if rows[sid]["cost"]["tokens"] != 0 or rows[sid]["cost"]["cost_usd"] != 0.0 or rows[sid]["cost"]["human_minutes"] != 0.0:
        print("not ok - %s cost must be tokens 0 / cost 0 / human 0" % sid)
        sys.exit(1)
if not (rows["t09-judge"]["marginal_value"]["zero_marginal_value"] and isinstance(rows["t09-judge"]["cost"], dict) and "unknown" in rows["t09-judge"]["cost"]):
    print("not ok - t09-judge should have zero marginal value and unknown cost")
    sys.exit(1)
print("ok - brier prediction=%.6f constant=%.1f(n=%d) trend_extrapolation=%.1f(n=%d) paired_n=%d" % (
    agg["prediction"]["brier"], agg["constant"]["brier"], agg["constant"]["n"],
    agg["trend_extrapolation"]["brier"], agg["trend_extrapolation"]["n"], agg["paired"]["n"]))
print("ok - calibration ece=%.4f mce=%.4f brier=%.6f small_n=%s" % (cal["ece"], cal["mce"], cal["brier"], cal["small_n"]))
print("ok - coverage due=%d labeled_real=%d independent_blind=%d observed_measurement=%d simulated_only=%d expired_no_label=%d not_due=%d usable=%.4f" % (
    c["due"], c["labeled_real"], c["labeled_real_independent_blind"], c["labeled_real_observed_measurement"],
    c["simulated_only"], c["expired_no_label"], c["not_due"], result["coverage"]["usable_label_coverage"]))
print("ok - low_value_sources=%s" % ",".join(low))

# decision: never declared valid without independent blind labels
if decision["decision"] != "insufficient_evidence" or decision["declared_valid"] or decision["validated"]:
    print("not ok - decision must be insufficient_evidence without independent blind labels: %r" % (decision["decision"],))
    sys.exit(1)
if "p-templating-leads-blind-2026-12" not in decision["simulated_only"]:
    print("not ok - simulated_blind prediction must be reported as simulated_only")
    sys.exit(1)
sim_item = [r for r in result["predictions"] if r["id"] == "p-templating-leads-blind-2026-12"][0]
if sim_item["status"] != "simulated_only" or sim_item["scored"]:
    print("not ok - simulated_blind prediction must not be scored")
    sys.exit(1)
print("ok - decision=%s declared_valid=false simulated_only=%d" % (decision["decision"], len(decision["simulated_only"])))

# supply-leads-differentiation hypothesis present, due 2027-06-30, falsifiable, not due
hyp = [p for p in led["predictions"] if p["id"] == "p-supply-leads-differentiation-2027"][0]
if hyp["due_at"] != "2027-06-30T23:59:59Z" or "falsification" not in hyp or hyp["label_source"] != "independent_blind":
    print("not ok - supply-leads-differentiation prediction incomplete")
    sys.exit(1)
print("ok - supply_leads_differentiation due=%s falsification=present status=%s" % (
    hyp["due_at"], [r for r in result["predictions"] if r["id"] == hyp["id"]][0]["status"]))

# lookahead refusal: an input observation collected after issued_at is refused
tmp_dir = tempfile.mkdtemp(prefix="taste-t12-lookahead-")
tmp_obs = os.path.join(tmp_dir, "observations-input-late.json")
try:
    doc = json.load(open(observations, encoding="utf-8"))
    for o in doc["observations"]:
        if o["id"] == "obs-github-julnov-2026-t02":
            o["collected_at"] = "2026-12-25T00:00:00Z"
    with open(tmp_obs, "w", encoding="utf-8") as handle:
        json.dump(doc, handle)
    proc = subprocess.run([sys.executable, "-B", script, "run", "--ledger", ledger, "--observations", tmp_obs,
                           "--labels", labels, "--now", now], capture_output=True, text=True)
    if proc.returncode == 0 or "lookahead_refused" not in proc.stdout:
        print("not ok - lookahead was not refused: %s" % proc.stdout.strip())
        sys.exit(1)
finally:
    shutil.rmtree(tmp_dir, ignore_errors=True)
print("ok - lookahead refused with lookahead_refused")

# outcome-only-after-due refusal: an outcome observation collected after due_at is refused
tmp_dir2 = tempfile.mkdtemp(prefix="taste-t12-lookahead-out-")
tmp_obs2 = os.path.join(tmp_dir2, "observations-outcome-late.json")
try:
    doc = json.load(open(observations, encoding="utf-8"))
    for o in doc["observations"]:
        if o["id"] == "obs-github-julnov-2026-t03demo":
            o["collected_at"] = "2026-12-24T12:00:00Z"  # after p-github-julnov-remeasure-2026's due_at 11:00:00Z
    with open(tmp_obs2, "w", encoding="utf-8") as handle:
        json.dump(doc, handle)
    proc = subprocess.run([sys.executable, "-B", script, "run", "--ledger", ledger, "--observations", tmp_obs2,
                           "--labels", labels, "--now", now], capture_output=True, text=True)
    if proc.returncode == 0 or "lookahead_refused" not in proc.stdout:
        print("not ok - outcome-after-due lookahead was not refused: %s" % proc.stdout.strip())
        sys.exit(1)
finally:
    shutil.rmtree(tmp_dir2, ignore_errors=True)
print("ok - outcome after due_at refused with lookahead_refused")

print("digest=%s" % result["result_digest"][:12])
print("summary=%s" % "taste-backtest-ok tests=TESTS predictions=%d due=%d labeled=%d unknown=%d not_due=%d brier=%.4f decision=%s" % (
    c["total"], c["due"], c["labeled_real"], c["unknown_no_label"], c["not_due"],
    agg["prediction"]["brier"], decision["decision"]))
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
SUMMARY="$(grep '^summary=' "$REPLAY_OUT" | tail -1 | sed 's/^summary=//')"
if [ -z "$DIGEST_SHORT" ] || [ -z "$SUMMARY" ]; then
  echo "taste-backtest-failed reason=digest" >&2
  exit 1
fi
SUMMARY="$(printf '%s' "$SUMMARY" | awk -v t="$TESTS_COUNT" '{gsub("TESTS", t); print}')"

# Amendment CLI: writes a new v2 file, keeps the frozen ledger untouched, backtest scores the original.
LEDGER_BEFORE="$(cat "$HERE/predictions.json")"
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/backtest.py" amend --ledger "$HERE/predictions.json" \
  --out "$AMEND_DIR/predictions.v2.json" --at "2026-12-24T16:00:00Z" --json \
  --amend "p-supply-wp-template-copies-trend-2026-12-24=direction=down;probability=0.45|recorded after the fact; not scored" > "$AMEND_DIR/amend.json"
LEDGER_AFTER="$(cat "$HERE/predictions.json")"
if [ "$LEDGER_BEFORE" != "$LEDGER_AFTER" ]; then
  echo "taste-backtest-failed reason=amend-changed-frozen-ledger" >&2
  exit 1
fi
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$NOW" "$AMEND_DIR/predictions.v2.json" <<'CHECKLY' || { echo "taste-backtest-failed reason=amend" >&2; exit 1; }
import json
import subprocess
import sys

here, now, v2 = sys.argv[1], sys.argv[2], sys.argv[3]
base = json.loads(subprocess.run([sys.executable, "-B", here + "/backtest.py", "run", "--now", now, "--json"],
                                 capture_output=True, text=True, check=True).stdout)
amended = json.loads(subprocess.run([sys.executable, "-B", here + "/backtest.py", "run", "--ledger", v2, "--now", now, "--json"],
                                    capture_output=True, text=True, check=True).stdout)
if amended["result"]["ledger_version"] != 2 or len(amended["result"]["amendments_ignored"]) != 1:
    print("not ok - amended ledger version/amendments_ignored wrong")
    sys.exit(1)
if amended["result"]["predictions"] != base["result"]["predictions"]:
    print("not ok - backtest scored an amended prediction instead of the frozen original")
    sys.exit(1)
if amended["decision"] != base["decision"]:
    print("not ok - decision changed after an amendment")
    sys.exit(1)
print("ok - amend creates v2 keeping original; backtest scores original")
CHECKLY
grep '^ok - amend' "$AMEND_DIR/amend.json" 2>/dev/null || true

echo "$SUMMARY digest=$DIGEST_SHORT"
