#!/bin/sh
# VER-02 (#158) offline replay: regenerate every result from the frozen protocol and frozen
# synthetic inputs, run the whole test suite, and print one assertable last line.
#
#   sh experiments/ver-02/replay.sh                      # regenerate the shipped results/
#   VER02_OUT=<dir> sh experiments/ver-02/replay.sh      # write there and compare with results/
#
# With VER02_OUT set the tracked `results/` is only read: the driver writes into that directory
# and the replay fails if what it produced differs from the shipped results. That is how
# `rust/tests/ver_02.rs` runs it, so `make verify` never rewrites tracked files.
#
# No network, no model calls, no money, never the real ~/.harness. Standard library Python only.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
RESULTS="$HERE/results"
OUT="${VER02_OUT:-$RESULTS}"

mkdir -p "$OUT"
python3 "$HERE/run.py" --out "$OUT" >/dev/null

if [ "$OUT" != "$RESULTS" ]; then
  if ! diff -ru "$RESULTS" "$OUT"; then
    echo "ver02-replay-failed reason=results-differ (regenerate with: python3 experiments/ver-02/run.py)" >&2
    exit 1
  fi
  echo "ok - regenerated results match the shipped experiments/ver-02/results byte for byte"
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/ver02-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
python3 "$HERE/tests/test_ver02.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |ver02 tests: )" || true
TESTS_LINE="$(grep '^ver02 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'ver02 tests: ([0-9]+)/\1 passed'; then
  echo "ver02-replay-failed reason=tests" >&2
  exit 1
fi

python3 - "$OUT" <<'PY'
import json, sys
out = sys.argv[1]
summary = json.load(open(out + "/summary.json", encoding="utf-8"))
drill = json.load(open(out + "/rollback-drill.json", encoding="utf-8"))
auto = json.load(open(out + "/auto-adopt.json", encoding="utf-8"))
problems = []
if summary.get("schema") != "harness.ver02.summary/v1":
    problems.append("bad summary schema")
if not summary.get("disjointness", {}).get("disjoint"):
    problems.append("holdout is not disjoint from training")
if not summary.get("budget_check", {}).get("ok"):
    problems.append("frozen budget exceeded")
cands = summary["candidates"]
accepted, rejected, cannot = summary["accepted"], summary["rejected"], summary["cannot_promote"]
if accepted != ["cand-fix"]:
    problems.append("unexpected accepted list %r" % (accepted,))
for cid in ("cand-memorize-old", "cand-constant-reject", "cand-escalate-all", "cand-fix-plus-overreach"):
    if cid not in rejected:
        problems.append("%s was not rejected" % cid)
for cid, row in cands.items():
    if row.get("production_enabled"):
        problems.append("%s enabled production without a human decision" % cid)
    if not row.get("human_decision_required"):
        problems.append("%s does not require a human decision" % cid)
    if cid in accepted and not row.get("promote_eligible"):
        problems.append("%s accepted but not promote_eligible" % cid)
if not auto.get("refused") or auto.get("allowed") or auto.get("production_enabled"):
    problems.append("auto_adopt was not refused")
if not drill.get("restores_old_digest"):
    problems.append("rollback drill did not restore the old digest")
if drill["rollback"]["restored_digest"] != drill["old_digest"]:
    problems.append("rollback restored a different digest")
if drill["apply"]["active_digest"] == drill["old_digest"]:
    problems.append("apply did not change the active digest")
if drill["final_state"]["active"]["id"] != "ver-v1":
    problems.append("final active version is not the old version")
if "severe_missed_verification_increase" not in drill["observation"]["triggers_fired"]:
    problems.append("rollback drill did not fire on severe missed-verification increase")
for path in (out + "/summary.json", out + "/rollback-drill.json", out + "/derivation.json"):
    text = open(path, encoding="utf-8").read()
    if "/Users/" in text or "/private/tmp/" in text:
        problems.append("absolute machine path in %s" % path)
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
ok = cands["cand-fix"]
old, new, delta = ok["old_summary"], ok["new_summary"], ok["delta"]
print("ok - old errors=%d missed=%d false_reject=%d human_minutes=%.1f" % (
    old["counts"]["errors"], old["counts"]["missed_verification"],
    old["counts"]["false_reject"], old["human_minutes"]))
print("ok - cand-fix errors=%d missed=%d false_reject=%d human_minutes=%.1f" % (
    new["counts"]["errors"], new["counts"]["missed_verification"],
    new["counts"]["false_reject"], new["human_minutes"]))
print("ok - delta missed=%+d false_reject=%+d human_escalation=%+d human_minutes=%+.1f" % (
    delta["missed_verification_count"], delta["false_reject_count"],
    delta["human_escalation_count"], delta["human_minutes"]))
print("ok - rejected=%s" % ",".join(sorted(rejected)))
print("ok - drill applied=%s restored=%s digest=%s" % (
    drill["apply"]["active_id"], drill["rollback"]["restored_id"], drill["rollback"]["restored_digest"][:12]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*ver02 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
ACCEPTED="$(python3 -c "import json,sys; print(len(json.load(open(sys.argv[1]))['accepted']))" "$OUT/summary.json")"
REJECTED="$(python3 -c "import json,sys; print(len(json.load(open(sys.argv[1]))['rejected']))" "$OUT/summary.json")"
echo "ver02-replay-ok tests=$TESTS_COUNT candidates=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['candidates_total'])" "$OUT/summary.json") accepted=$ACCEPTED rejected=$REJECTED rollback_ok=true"
