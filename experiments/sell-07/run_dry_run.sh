#!/bin/sh
# SELL-07 offline dry run (issue #38): exercise the whole feedback loop on synthetic data
# only — freeze check -> regenerate sample -> SELL-06 funnel report per arm -> SELL-05 timed
# trial action (offline, scratch dirs) -> decision record + candidate for #25 -> next-round
# re-measurement (keep / revert / insufficient) -> freeze-before-run check.
#
# Offline only: no network, no publishing, no customer contact, no telemetry; nothing touches
# the real ~/.harness (the trial runs in its own scratch HARNESS_HOME/TMPDIR; python reads
# only the files named on its command line).
#
# Usage:
#   sh experiments/sell-07/run_dry_run.sh [--out DIR] [--results DIR] [--no-trial]
#
# --out        scratch directory for intermediate outputs (default: a mktemp directory)
# --results    where decision.json / decision.md / candidate-for-25.json / remeasure.json /
#              dry-run.json / trial-signal.json are written (default: <out>/results). The committed
#              copy is refreshed only when asked: --results experiments/sell-07/results
# --no-trial   skip the SELL-05 timed trial action and use the recorded trial result
#              (results/trial-signal.json) instead of running it again
#
# The trial signal records the harness version the trial built (try.sh's `version=` line). A
# version other than the frozen fixed_design.harness_version is a recorded deviation in
# dry-run.json (check-freeze lists it under `deviations`); it does not fail the dry run.
#
# Exit 0 when every step passes and the expected decisions/verdicts hold; 1 otherwise.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
OUT=""
RESULTS=""
RUN_TRIAL=1
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --results) RESULTS="$2"; shift 2 ;;
    --no-trial) RUN_TRIAL=0; shift ;;
    *) echo "run_dry_run: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ -z "$OUT" ]; then OUT="$(mktemp -d "${TMPDIR:-/tmp}/sell07-dry-run.XXXXXX")"; fi
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"
if [ -z "$RESULTS" ]; then RESULTS="$OUT/results"; fi
case "$RESULTS" in
  /*) ;;
  *) RESULTS="$(pwd -P)/$RESULTS" ;;
esac
mkdir -p "$RESULTS"

STARTED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
START_EPOCH="$(date +%s)"
echo "# SELL-07 dry run (synthetic data only; no publishing, no customer contact, no telemetry)"
echo "started_at=$STARTED_AT out=$OUT"

# 1. Freeze check: thresholds, rules hash, sample generator hash, freeze digest.
python3 "$HERE/feedback.py" check-freeze --freeze "$HERE/FREEZE.json" --rules "$HERE/rules.json" > "$OUT/freeze-check-before.json"
echo "step=freeze_check ok=yes"

# 2. Regenerate the synthetic sample in scratch and compare with the committed one.
python3 "$HERE/samples/make_sample.py" --out "$OUT/samples" >/dev/null
for name in round.json round-a/events.jsonl round-a/impressions.jsonl round-b/events.jsonl round-b/impressions.jsonl next-round/events.jsonl next-round/impressions.jsonl next-round/round.json; do
  if ! cmp -s "$OUT/samples/$name" "$HERE/samples/$name"; then
    echo "run_dry_run: regenerated $name differs from the committed sample" >&2
    exit 1
  fi
done
echo "step=sample_regenerated identical=yes"

# 3. SELL-06 funnel report per arm (reuse the SELL-06 tooling unchanged).
python3 "$HERE/../sell-06/funnel.py" report \
  --events "$HERE/samples/round-a/events.jsonl" --impressions "$HERE/samples/round-a/impressions.jsonl" \
  --as-of 2026-12-21T12:00:00Z --out "$OUT/report-a.json" --md "$OUT/report-a.md" >/dev/null
python3 "$HERE/../sell-06/funnel.py" report \
  --events "$HERE/samples/round-b/events.jsonl" --impressions "$HERE/samples/round-b/impressions.jsonl" \
  --as-of 2026-12-21T12:00:00Z --out "$OUT/report-b.json" --md "$OUT/report-b.md" >/dev/null
python3 "$HERE/../sell-06/funnel.py" report \
  --events "$HERE/samples/next-round/events.jsonl" --impressions "$HERE/samples/next-round/impressions.jsonl" \
  --as-of 2026-12-28T12:00:00Z --out "$OUT/report-next.json" --md "$OUT/report-next.md" >/dev/null
echo "step=funnel_reports arms=2 next_round=1"

# 4. The SELL-05 timed trial action (offline; scratch dirs only). Its last line must be
#    sell05-try-ok; the trial_runs signal feeds the launch_failure rule.
TRIAL_SIGNAL="$RESULTS/trial-signal.json"
TRIAL_LOG="$OUT/trial.log"
RECORDED_TRIAL="$HERE/results/trial-signal.json"
TRIAL_SECONDS="0"
TRIAL_STATUS="not_run"
if [ "$RUN_TRIAL" = 1 ]; then
  T0="$(date +%s)"
  TARGET_ARG=""
  if [ -d "$REPO/target" ]; then TARGET_ARG="--target $REPO/target"; fi
  # shellcheck disable=SC2086
  if sh "$HERE/../sell-05/try.sh" $TARGET_ARG --root "$OUT/trial-root" > "$TRIAL_LOG" 2>&1; then
    TRIAL_STATUS="pass"
  else
    TRIAL_STATUS="fail"
  fi
  T1="$(date +%s)"
  TRIAL_SECONDS="$((T1 - T0))"
  LAST="$(tail -1 "$TRIAL_LOG" | tr -d '\r')"
  # The version the trial built and tested: try.sh prints `commit=... version=...` (rust/Cargo.toml).
  TRIAL_VERSION="$(sed -n 's/^commit=[^ ]* version=\([^ ]*\).*/\1/p' "$TRIAL_LOG" | head -1)"
  if [ -z "$TRIAL_VERSION" ]; then TRIAL_VERSION="unknown"; fi
  if [ "$TRIAL_STATUS" = "pass" ] && [ "$LAST" = "sell05-try-ok" ]; then
    REACHED=1
    FAILED_JSON="[]"
  else
    REACHED=0
    FAILED_JSON="[\"trial action did not print sell05-try-ok (status=$TRIAL_STATUS last=$LAST)\"]"
  fi
  printf '{"started":1,"reached_expected_output":%s,"failed":%s,"action":"sh experiments/sell-05/try.sh","expected_output":"sell05-try-ok","duration_s":%s,"status":"%s","harness_version":"%s","log":"results/trial.log"}\n' \
    "$REACHED" "$FAILED_JSON" "$TRIAL_SECONDS" "$TRIAL_STATUS" "$TRIAL_VERSION" > "$OUT/trial-signal.json"
  cp "$OUT/trial-signal.json" "$RESULTS/trial-signal.json"
  # Sanitize the log: replace the scratch path with <scratch> so no machine path is committed.
  sed "s|$OUT|<scratch>|g" "$TRIAL_LOG" > "$RESULTS/trial.log"
  TRIAL_SIGNAL="$OUT/trial-signal.json"
  echo "step=trial_action status=$TRIAL_STATUS last=$LAST duration_s=$TRIAL_SECONDS harness_version=$TRIAL_VERSION"
else
  if [ ! -f "$TRIAL_SIGNAL" ]; then TRIAL_SIGNAL="$RECORDED_TRIAL"; fi
  if [ ! -f "$TRIAL_SIGNAL" ]; then echo "run_dry_run: --no-trial needs results/trial-signal.json" >&2; exit 2; fi
  echo "step=trial_action skipped=yes recorded=$TRIAL_SIGNAL"
fi

# 5. Decision record (decision rules applied to round 1) and candidate for #25.
python3 "$HERE/feedback.py" decide --freeze "$HERE/FREEZE.json" --rules "$HERE/rules.json" \
  --round "$HERE/samples/round.json" --trial-signal "$TRIAL_SIGNAL" \
  --out "$RESULTS/decision.json" --md "$RESULTS/decision.md" \
  --candidate-out "$RESULTS/candidate-for-25.json" \
  --now "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "step=decide wrote=$RESULTS/decision.json"

# 6. Next-round re-measurement of the same metric against the baseline round.
python3 "$HERE/feedback.py" remeasure --freeze "$HERE/FREEZE.json" --rules "$HERE/rules.json" \
  --baseline "$RESULTS/decision.json" --round "$HERE/samples/next-round/round.json" \
  --out "$RESULTS/remeasure.json" --md "$RESULTS/remeasure.md" \
  --now "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "step=remeasure wrote=$RESULTS/remeasure.json"

FINISHED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
END_EPOCH="$(date +%s)"
DURATION="$((END_EPOCH - START_EPOCH))"
python3 - "$OUT" "$RESULTS" "$STARTED_AT" "$FINISHED_AT" "$DURATION" "$TRIAL_STATUS" "$TRIAL_SECONDS" "$HERE" "$TRIAL_SIGNAL" <<'PY'
import json, os, re, subprocess, sys
out, results, started_at, finished_at, duration, trial_status, trial_seconds, here, trial_signal_path = sys.argv[1:10]
here = os.path.abspath(here)

def trial_harness_version(signal_path):
    """The harness version the trial built: the signal's harness_version, else the `version=`
    that try.sh printed in the trial.log beside the signal (signals recorded before the field)."""
    try:
        signal = json.load(open(signal_path, encoding="utf-8"))
    except (OSError, ValueError):
        signal = {}
    if signal.get("harness_version"):
        return signal["harness_version"], "trial-signal.json"
    log = os.path.join(os.path.dirname(os.path.abspath(signal_path)), "trial.log")
    try:
        match = re.search(r"^commit=\S* version=(\S+)", open(log, encoding="utf-8").read(), re.M)
    except OSError:
        match = None
    return (match.group(1), "trial.log") if match else ("unknown", "not recorded")
freeze = json.load(open(os.path.join(here, "FREEZE.json"), encoding="utf-8"))
rules = json.load(open(os.path.join(here, "rules.json"), encoding="utf-8"))
decision = json.load(open(os.path.join(results, "decision.json"), encoding="utf-8"))
remeasure = json.load(open(os.path.join(results, "remeasure.json"), encoding="utf-8"))
candidate = json.load(open(os.path.join(results, "candidate-for-25.json"), encoding="utf-8"))
report_a = json.load(open(os.path.join(out, "report-a.json"), encoding="utf-8"))
report_b = json.load(open(os.path.join(out, "report-b.json"), encoding="utf-8"))
report_next = json.load(open(os.path.join(out, "report-next.json"), encoding="utf-8"))

problems = []
def check(cond, message):
    if not cond:
        problems.append(message)

# Funnel numbers on the synthetic sample.
ma, mb, mn = report_a["metric"], report_b["metric"], report_next["metric"]
check((ma["numerator"], ma["denominator"], ma["rate"]) == (21, 42, 0.5), "arm A metric %r" % ((ma["numerator"], ma["denominator"], ma["rate"]),))
check((mb["numerator"], mb["denominator"], mb["rate"]) == (0, 40, 0.0), "arm B metric %r" % ((mb["numerator"], mb["denominator"], mb["rate"]),))
check((mn["numerator"], mn["denominator"], mn["rate"]) == (12, 40, 0.3), "next round metric %r" % ((mn["numerator"], mn["denominator"], mn["rate"]),))
check(ma["immature_users"] == 6 and mb["immature_users"] == 5 and mn["immature_users"] == 4, "immature counts")
check(ma["paid_evidence"]["users"] == 0 and mb["paid_evidence"]["users"] == 0 and mn["paid_evidence"]["users"] == 0, "no paid events in the synthetic sample")
check(report_a["data_quality"]["unqualified_task_accepted"] == 4 and report_b["data_quality"]["unqualified_task_accepted"] == 18, "unqualified attempts")
check(all(s.startswith("synthetic") for s in report_a["data_quality"]["event_sources"] + report_b["data_quality"]["event_sources"]), "synthetic sources only")

# Decision record: arm A demand_signal -> continue; arm B delivery_failure -> candidate for #25.
arms = {a["variant"]: a for a in decision["arms"]}
a, b = arms.get("A-coordination-cost"), arms.get("B-locate-the-wait")
check(a is not None and a["outcome"] == "demand_signal" and a["action"] == "continue_next_round", "arm A outcome %r" % (a and a["outcome"],))
check(b is not None and b["outcome"] == "delivery_failure" and b["action"] == "candidate_for_25", "arm B outcome %r" % (b and b["outcome"],))
d = decision["decision"]
check(d["status"] == "decided" and d["outcome"] == "delivery_failure" and d["action"] == "candidate_for_25", "decision %r" % (d,))
check(d["arm"] == "B-locate-the-wait" and d["owner"], "decision arm/owner")
check(isinstance(d["counterexample"], str) and len(d["counterexample"]) > 20, "counterexample missing")
check(decision["provenance"] == "synthetic", "provenance")
check(decision["market_validation"]["todo"] is True and decision["market_validation"]["purchase_claimed"] is False, "market validation guard")
check(decision["freeze"]["frozen_at"] == freeze["frozen_at"], "freeze time in decision")
check(candidate.get("schema") == "harness.sell.feedback.candidate/v1" and candidate.get("id", "").startswith("Q-sell07-")
      and candidate.get("target_queue") == "Danceiny/harness#25" and candidate.get("provenance") == "synthetic"
      and candidate.get("source_kind") == "repeated-failure", "candidate for #25 %r" % (candidate.get("id"),))
check("unknown" in json.dumps(candidate["budget"]).lower(), "candidate budget unknown fields")

# Next-round re-measurement: same metric, keep at +30.00 pp >= 10 pp.
nr = remeasure["arms"][0]
check(remeasure["verdict"] == "keep" and nr["verdict"] == "keep" and nr["delta_pp"] == 30.0, "remeasure verdict %r %r" % (remeasure["verdict"], nr.get("delta_pp")))
check(remeasure["metric"] == freeze["metric"]["name"] == decision["next_round"]["same_metric"], "same metric")
check(remeasure["freeze"]["minimum_meaningful_difference_pp"] == 10 and remeasure["freeze"]["freeze_digest"] == decision["freeze"]["freeze_digest"], "freeze binding")
check(remeasure["market_validation"]["todo"] is True and remeasure["market_validation"]["purchase_claimed"] is False, "remeasure market validation guard")

doc = {
    "schema": "harness.sell.feedback.dry-run/v1",
    "experiment": "SELL-07",
    "issue": "Danceiny/harness#38",
    "provenance": "synthetic",
    "started_at": started_at,
    "finished_at": finished_at,
    "duration_s": int(duration),
    "freeze_digest": decision["freeze"]["freeze_digest"],
    "rules_sha256": decision["freeze"]["rules_sha256"],
    "frozen_at": freeze["frozen_at"],
    "trial_action": {"status": trial_status, "duration_s": int(trial_seconds), "expected_output": "sell05-try-ok",
                     "harness_version": trial_harness_version(trial_signal_path)[0],
                     "harness_version_source": trial_harness_version(trial_signal_path)[1]},
    "results": {
        "arm_a": {"variant": "A-coordination-cost", "numerator": ma["numerator"], "denominator": ma["denominator"], "rate": ma["rate"], "outcome": a["outcome"], "action": a["action"]},
        "arm_b": {"variant": "B-locate-the-wait", "numerator": mb["numerator"], "denominator": mb["denominator"], "rate": mb["rate"], "outcome": b["outcome"], "action": b["action"]},
        "candidate_for_25": candidate["id"],
        "next_round": {"numerator": mn["numerator"], "denominator": mn["denominator"], "rate": mn["rate"], "delta_pp": nr["delta_pp"], "verdict": remeasure["verdict"]},
    },
    "ok": not problems,
    "problems": problems,
    "note": "Synthetic dry run only. Market validation stays open (todo=true); a trial is not a purchase; no publishing, no customer contact, no telemetry.",
}
with open(os.path.join(results, "dry-run.json"), "w", encoding="utf-8") as handle:
    handle.write(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")

# The freeze must have been written before the dry run started, and the dry run must carry the same freeze digest.
check_code = subprocess.run([sys.executable, os.path.join(here, "feedback.py"), "check-freeze",
                             "--freeze", os.path.join(here, "FREEZE.json"), "--rules", os.path.join(here, "rules.json"),
                             "--dry-run", os.path.join(results, "dry-run.json")], capture_output=True, text=True)
freeze_after = json.loads(check_code.stdout) if check_code.stdout.strip() else {"ok": False, "problems": ["no output"]}
if not freeze_after.get("ok") or not freeze_after.get("frozen_before_dry_run"):
    problems.append("freeze-before-run check failed: %s" % freeze_after.get("problems"))
doc["problems"] = problems
doc["ok"] = not problems
doc["frozen_before_dry_run"] = freeze_after.get("frozen_before_dry_run")
doc["deviations"] = freeze_after.get("deviations", [])
doc["freeze_check_after"] = freeze_after
with open(os.path.join(results, "dry-run.json"), "w", encoding="utf-8") as handle:
    handle.write(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")

if problems:
    print("sell07-dry-run-failed problems=%s" % "; ".join(problems))
    sys.exit(1)
print("sell07-dry-run-ok started_at=%s frozen_at=%s arm_a=%d/%d=%.4f(%s->%s) arm_b=%d/%d=%.4f(%s->%s) candidate=%s next_round=%d/%d=%.4f delta=%+.2fpp verdict=%s trial=%s duration_s=%s harness_version=%s deviations=%d" % (
    started_at, freeze["frozen_at"], ma["numerator"], ma["denominator"], ma["rate"], a["outcome"], a["action"],
    mb["numerator"], mb["denominator"], mb["rate"], b["outcome"], b["action"], candidate["id"],
    mn["numerator"], mn["denominator"], mn["rate"], nr["delta_pp"], remeasure["verdict"], trial_status, duration,
    doc["trial_action"]["harness_version"], len(doc["deviations"])))
for deviation in doc["deviations"]:
    print("sell07-deviation %s" % deviation)
PY
