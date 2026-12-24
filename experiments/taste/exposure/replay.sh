#!/bin/sh
# Taste RSI T10 (#150) offline replay: run the whole exposure test suite, run the synthetic
# rehearsal for all five scored scenarios twice (asserting byte-identical results), check the
# frozen protocol hash and the input versions, and print one assertable last line.
#
#   sh experiments/taste/exposure/replay.sh
#
# No network, no model calls, no money, no wall clock, no real participants, no personal data,
# never the real ~/.harness. REHEARSAL ONLY: every number is synthetic and the status stays
# pending_real_audience (待验证).
# Prints: taste-exposure-ok tests=N/N scenarios=5 recovered=5 status=pending_real_audience synthetic=true digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-exposure-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-exposure-replay.XXXXXX")"
BUNDLE_A="$(mktemp "${TMPDIR:-/tmp}/taste-exposure-a.XXXXXX")"
BUNDLE_B="$(mktemp "${TMPDIR:-/tmp}/taste-exposure-b.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT" "$BUNDLE_A" "$BUNDLE_B"' EXIT

export PYTHONDONTWRITEBYTECODE=1

# 1. Run the whole test suite and require an all-passed summary.
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_exposure.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste exposure tests: )" || true
TESTS_LINE="$(grep '^taste exposure tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste exposure tests: ([0-9]+)/\1 passed'; then
  echo "taste-exposure-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste exposure tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# 2. Protocol summary and status: protocol-only mode stays pending_real_audience.
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/exposure.py" protocol >"$REPLAY_OUT" 2>&1 || { cat "$REPLAY_OUT" >&2; echo "taste-exposure-failed reason=protocol" >&2; exit 1; }
if ! grep -q '^status=pending_real_audience$' "$REPLAY_OUT"; then
  cat "$REPLAY_OUT" >&2
  echo "taste-exposure-failed reason=protocol-status" >&2
  exit 1
fi
grep -E '^(taste exposure protocol|status=|arms:|fixture:|audience:|sample size:|schedule:|re-test:|outcomes:|classification:)' "$REPLAY_OUT" || true

# 3. Rehearse all five scenarios twice; both runs must be byte-identical JSON.
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/rehearse.py" rehearse --scenario all --json >"$BUNDLE_A" 2>"$REPLAY_OUT" || { cat "$REPLAY_OUT" >&2; echo "taste-exposure-failed reason=rehearsal-a" >&2; exit 1; }
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/rehearse.py" rehearse --scenario all --json >"$BUNDLE_B" 2>"$REPLAY_OUT" || { cat "$REPLAY_OUT" >&2; echo "taste-exposure-failed reason=rehearsal-b" >&2; exit 1; }
if ! cmp -s "$BUNDLE_A" "$BUNDLE_B"; then
  echo "not ok - rehearsal output changed across two runs" >&2
  echo "taste-exposure-failed reason=nondeterministic_rehearsal" >&2
  exit 1
fi

# 4. Assert the bundle: 5 scenarios recovered, synthetic flags, pending status, no private data.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$BUNDLE_A" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-exposure-failed reason=checks" >&2; exit 1; }
import json
import os
import sys

here = sys.argv[1]
sys.path.insert(0, here)
import exposure  # noqa: E402
import rehearse  # noqa: E402

problems = []
protocol = exposure.load_protocol()
bundle = json.load(open(sys.argv[2], encoding="utf-8"))
inputs = rehearse.verify_inputs()
if not inputs["ok"]:
    problems.append("input version mismatch: %r" % (inputs["mismatches"],))
if protocol["protocol_sha256"] != exposure.protocol_sha256():
    problems.append("protocol sha256 mismatch")
if bundle.get("protocol_sha256") != protocol["protocol_sha256"]:
    problems.append("bundle protocol sha256 mismatch")
if bundle.get("status") != "pending_real_audience":
    problems.append("bundle status is not pending_real_audience: %r" % (bundle.get("status"),))
if not (bundle.get("synthetic") is True and bundle.get("simulated") is True):
    problems.append("bundle is not marked synthetic/simulated")
if bundle.get("human_results") or bundle.get("not_human_results") is not True:
    problems.append("bundle human-results flags are wrong")
if bundle.get("rehearsal_only") is not True:
    problems.append("bundle is not marked rehearsal_only")
scenarios = bundle.get("scenarios") or []
if len(scenarios) != 5:
    problems.append("expected 5 scenarios, got %d" % len(scenarios))
expected = {"first_sight_dislike": "first_sight_dislike", "usability_issue": "usability_issue",
            "familiarity_gain": "familiarity_gain", "fatigue": "fatigue", "null_effect": "null_effect"}
seen = {}
for report in scenarios:
    name = report["scenario"]
    seen[name] = report["classified_label"]
    if report["classified_label"] != expected.get(name):
        problems.append("%s classified as %s" % (name, report["classified_label"]))
    if report.get("synthetic") is not True or report.get("simulated") is not True:
        problems.append("%s report lacks synthetic/simulated flags" % name)
    if report.get("human_results") is not False or report.get("not_human_results") is not True:
        problems.append("%s report human_results flags are wrong" % name)
    if report.get("status") != "pending_real_audience":
        problems.append("%s report status is %r" % (name, report.get("status")))
    if report.get("rehearsal_only") is not True:
        problems.append("%s report is not rehearsal_only" % name)
    if report.get("protocol_sha256") != protocol["protocol_sha256"]:
        problems.append("%s report protocol sha mismatch" % name)
    have_hits = report.get("rule_hits") or {}
    if "fatigue" not in have_hits or "usability_failure_override" not in have_hits:
        problems.append("%s report missing rule_hits" % name)
    exposure.assert_no_auto_promotion(report)
    for key in ("estimate", "ci", "per_arm"):
        if key not in report:
            problems.append("%s report missing %s" % (name, key))
if sorted(seen) != sorted(expected):
    problems.append("scenario set mismatch: %r" % (seen,))
if bundle.get("summary", {}).get("recovered") != 5:
    problems.append("summary recovered != 5")
if exposure.scan_private(bundle, "bundle"):
    problems.append("private data in bundle: %r" % (exposure.scan_private(bundle, "bundle"),))
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)

# The fatigue scenario must show a negative DID with a CI upper bound below zero.
fatigue = [r for r in scenarios if r["scenario"] == "fatigue"][0]
fc = fatigue["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]
if not (fc["did"] <= -0.05 and fc["ci95"][1] < 0.0):
    print("not ok - fatigue DID/CI unexpected: %r" % (fc,))
    sys.exit(1)

for report in scenarios:
    ci = report["ci"]
    print("ok - scenario %-20s expected=%-20s classified=%-20s did_choice=%+.4f ci95=[%+.4f,%+.4f]" % (
        report["scenario"], report["expected_label"], report["classified_label"],
        report["estimate"], ci[0], ci[1]))
print("ok - protocol sha256=%s" % protocol["protocol_sha256"][:12])
print("ok - states pending_real_audience synthetic=true simulated=true not_human_results=true")
print("ok - deterministic replay: bundle identical across two runs")
print("digest=%s" % bundle["scenarios"][0]["dataset_digest"][:12])
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
if [ -z "$DIGEST_SHORT" ]; then
  echo "taste-exposure-failed reason=digest" >&2
  exit 1
fi

echo "taste-exposure-ok tests=$TESTS_COUNT scenarios=5 recovered=5 status=pending_real_audience synthetic=true digest=$DIGEST_SHORT"
