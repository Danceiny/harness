#!/bin/sh
# VER-01 (#157) offline replay: regenerate the attribution report, the reproduction cases and
# the IDV adapter report from rules.json + protocol.json, run the whole test suite, and print
# one assertable last line.
#
#   sh experiments/ver-01/replay.sh
#
# No network, no model calls, no money, never the real ~/.harness, no dependency on the harness
# binary or Rust (the experiment is Python standard library only).
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
PYTHON="${PYTHON:-python3}"

"$PYTHON" -B "$HERE/run.py" --seed 1 \
  --out "$HERE/results/report.json" \
  --repro-out "$HERE/results/repro.json" >/dev/null
"$PYTHON" -B "$HERE/run.py" --idv \
  --out "$HERE/results/idv-report.json" >/dev/null

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/ver01-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
"$PYTHON" -B "$HERE/tests/test_ver01.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |ver01 tests: )" || true
TESTS_LINE="$(grep '^ver01 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'ver01 tests: ([0-9]+)/\1 passed'; then
  echo "ver01-replay-failed reason=tests" >&2
  exit 1
fi

"$PYTHON" - "$HERE" <<'PY'
import json, sys
here = sys.argv[1]
report = json.load(open(here + "/results/report.json", encoding="utf-8"))
repro = json.load(open(here + "/results/repro.json", encoding="utf-8"))
idv = json.load(open(here + "/results/idv-report.json", encoding="utf-8"))
protocol = json.load(open(here + "/protocol.json", encoding="utf-8"))
problems = []
overall = report["overall"]
counts = overall["class_counts"]
if report["checks"]["report_problems"]:
    problems.append("report problems: %s" % report["checks"]["report_problems"])
if repro["checks"]["repro_problems"]:
    problems.append("repro problems: %s" % repro["checks"]["repro_problems"])
if idv["checks"]["report_problems"]:
    problems.append("idv problems: %s" % idv["checks"]["report_problems"])
if overall["verifier_errors"] != counts["false_accept"] + counts["false_reject"]:
    problems.append("verifier errors are not false_accept + false_reject")
if overall["non_errors"] != counts["missing_evidence"] + counts["requirement_change"]:
    problems.append("non-errors are not missing_evidence + requirement_change")
for kind in protocol["acceptance"]["must_not_count_as_verifier_error"]:
    if any(d["classification"] == kind and d["verifier_error"] for d in report["decisions"]):
        problems.append("%s counted as a verifier error" % kind)
for kind in protocol["acceptance"]["reproduction_kinds"]:
    case = next((c for c in repro["cases"] if c["kind"] == kind), None)
    if case is None or not case.get("reproduced"):
        problems.append("no reproduced case for %s" % kind)
for version, metrics in report["versions"].items():
    rate = metrics["error_rate"]
    if rate["denominator"] != sum(metrics["feedback"]["counts"][name]
                                  for name in ("false_accept", "false_reject", "missing_evidence", "requirement_change")):
        problems.append("%s error_rate denominator mismatch" % version)
    if rate["denominator"] == 0 and rate["value"] is not None:
        problems.append("%s zero denominator must be null" % version)
idv_version = idv["versions"].get("idv-blind-v1", {})
if idv_version.get("error_rate", {}).get("value") is not None:
    problems.append("idv zero-feedback error rate must be null")
if idv_version.get("reverification_agreement", {}).get("value") != 1.0:
    problems.append("idv agreement must be 1.0")
if not all(field["sum"] is None for field in idv_version.get("cost", {}).values()):
    problems.append("idv cost must stay unknown")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - report classes=%s verifier_errors=%d non_errors=%d duplicates_removed=%d deduped=%d" % (
    " ".join("%s:%d" % (k, counts[k]) for k in ("false_accept", "false_reject", "missing_evidence",
                                                "requirement_change", "unknown")),
    overall["verifier_errors"], overall["non_errors"], overall["duplicates_removed"],
    overall["feedback_deduped"]))
print("ok - repro %s" % " ".join("%s=%s" % (c["kind"], c["reproduced"]) for c in repro["cases"]))
print("ok - idv agreement=%d/%d error_rate=null feedback=%d" % (
    idv_version["reverification_agreement"]["agreed"], idv_version["reverification_agreement"]["compared"],
    idv["overall"]["feedback_deduped"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*ver01 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
"$PYTHON" - "$HERE" "$TESTS_COUNT" <<'PY'
import json, sys
here, tests = sys.argv[1], sys.argv[2]
overall = json.load(open(here + "/results/report.json", encoding="utf-8"))["overall"]
c = overall["class_counts"]
print("ver01-replay-ok tests=%s feedback=%d deduped=%d errors=%d false_accept=%d false_reject=%d "
      "missing_evidence=%d requirement_change=%d unknown=%d duplicates_removed=%d" % (
          tests, overall["feedback_raw"], overall["feedback_deduped"], overall["verifier_errors"],
          c["false_accept"], c["false_reject"], c["missing_evidence"], c["requirement_change"],
          c["unknown"], overall["duplicates_removed"]))
PY
