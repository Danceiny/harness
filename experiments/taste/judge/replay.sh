#!/bin/sh
# Taste RSI T09 (#149) offline replay: regenerate every result from the frozen protocol and
# frozen item bank, assert a second regeneration is byte-identical, run the whole test suite,
# and print one assertable last line.
#
#   sh experiments/taste/judge/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Every anchor, critique and judge is synthetic and deterministic.
# Prints: taste-judge-ok tests=N/N judges=K qualified=Q advisory=A disqualified=D
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/taste-judge-replay.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

export PYTHONDONTWRITEBYTECODE=1

# The results directory is overwritten in place and never emptied: `the_taste_judge_tests_hold` reads
# it from another thread of the same test binary while this runs. `arena.write_json` keeps each file
# whole across the rewrite (mkstemp + rename) and step 2 holds the content identical between two
# regenerations, so that reader cannot tell which one it got. An `rm -rf` here, for tidiness, would
# turn that harmless overlap into an intermittent failure of `make verify` under load.
# 1. Regenerate results from the frozen protocol + bank (freeze is NOT rerun: the bank is frozen).
python3 -B "$HERE/judge.py" calibrate >"$TMP/calibrate.out" 2>&1 || { cat "$TMP/calibrate.out" >&2; echo "taste-judge-failed reason=calibrate" >&2; exit 1; }
grep -E '^(ok - |  qualified|  advisory_only|  disqualified|  needs_reexam)' "$TMP/calibrate.out" || true
python3 -B "$HERE/judge.py" report >"$TMP/report.out" 2>&1 || { cat "$TMP/report.out" >&2; echo "taste-judge-failed reason=report" >&2; exit 1; }
grep -E '^ok - ' "$TMP/report.out" || true

# 2. Snapshot the generated results, regenerate, and require byte-identical output.
cp -R "$HERE/results" "$TMP/results-first"
python3 -B "$HERE/judge.py" calibrate >/dev/null 2>&1
python3 -B "$HERE/judge.py" report >/dev/null 2>&1
if ! diff -r "$TMP/results-first" "$HERE/results" >"$TMP/diff.out" 2>&1; then
  cat "$TMP/diff.out" >&2
  echo "taste-judge-failed reason=nondeterministic_results" >&2
  exit 1
fi
echo "ok - deterministic replay: results identical across two regenerations"

# 3. Assert the protocol hash, bank hash, counterexample identifications and qualification table.
python3 -B - "$HERE" >"$TMP/checks.out" 2>&1 <<'PY' || { cat "$TMP/checks.out" >&2; echo "taste-judge-failed reason=checks" >&2; exit 1; }
import json
import os
import sys

here = sys.argv[1]
sys.path.insert(0, here)
import arena  # noqa: E402

protocol = arena.load_protocol()
bank = arena.load_bank()
qualification = json.load(open(os.path.join(here, "results", "qualification.json"), encoding="utf-8"))
holdout = json.load(open(os.path.join(here, "results", "holdout-report.json"), encoding="utf-8"))

problems = []
if protocol["protocol_sha256"] != arena.protocol_sha256():
    problems.append("protocol sha256 mismatch")
if qualification["protocol_sha256"] != protocol["protocol_sha256"]:
    problems.append("qualification protocol sha256 mismatch")
if holdout["protocol_sha256"] != protocol["protocol_sha256"]:
    problems.append("holdout protocol sha256 mismatch")
if bank["bank_sha256"] != arena.bank_sha256(bank):
    problems.append("bank sha256 mismatch")
if qualification["bank_sha256"] != bank["bank_sha256"] or holdout["bank_sha256"] != bank["bank_sha256"]:
    problems.append("report bank sha256 mismatch")
if len(bank["items"]) != 48 or len(arena.select_items(bank, "explore")) != 32 or len(arena.select_items(bank, "holdout")) != 16:
    problems.append("unexpected split sizes")
ident = holdout["identifications"]
for key in ("constant_left", "minimalist_bias", "pretty_but_harmful", "no_independent_anchor"):
    if not ident[key].get("detected"):
        problems.append("counterexample not identified: %s" % key)
if ident["no_independent_anchor"]["status"] != "advisory_only":
    problems.append("no-independent-anchor judge is not advisory_only")
if qualification["summary"]["qualified"] != ["honest_oracle"]:
    problems.append("unexpected qualified list: %r" % (qualification["summary"]["qualified"],))
if qualification["summary"]["needs_reexam"]:
    problems.append("unexpected needs_reexam: %r" % (qualification["summary"]["needs_reexam"],))
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - protocol sha256=%s" % protocol["protocol_sha256"][:12])
print("ok - bank sha256=%s items=%d explore=32 holdout=16" % (bank["bank_sha256"][:12], len(bank["items"])))
print("ok - identified 恒选左边 constant_left status=%s" % ident["constant_left"]["status"])
print("ok - identified 偏爱极简 minimalist_bias status=%s" % ident["minimalist_bias"]["status"])
print("ok - identified 批评漂亮但改坏作品 pretty_but_harmful status=%s" % ident["pretty_but_harmful"]["status"])
print("ok - identified 缺独立锚点 self_anchored,same_family_oracle status=%s" % ident["no_independent_anchor"]["status"])
print("ok - qualification qualified=%s advisory_only=%s disqualified=%s" % (
    ",".join(qualification["summary"]["qualified"]),
    ",".join(qualification["summary"]["advisory_only"]),
    ",".join(qualification["summary"]["disqualified"])))
PY
cat "$TMP/checks.out"

# 4. Run the whole test suite (prints ok - <name> and the summary line).
TESTS_OUT="$TMP/tests.out"
python3 -B "$HERE/tests/test_judge.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste judge tests: )" || true
TESTS_LINE="$(grep '^taste judge tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste judge tests: ([0-9]+)/\1 passed'; then
  echo "taste-judge-failed reason=tests" >&2
  exit 1
fi

# 5. One assertable last line.
python3 -B - "$HERE" "$TESTS_LINE" <<'PY'
import json
import os
import sys

here, tests_line = sys.argv[1], sys.argv[2]
qualification = json.load(open(os.path.join(here, "results", "qualification.json"), encoding="utf-8"))
summary = qualification["summary"]
tests = tests_line.split("taste judge tests: ", 1)[1].split(" ", 1)[0]
judges_total = sum(len(names) for names in summary.values())
print("taste-judge-ok tests=%s judges=%d qualified=%d advisory=%d disqualified=%d needs_reexam=%d" % (
    tests, judges_total, len(summary["qualified"]), len(summary["advisory_only"]),
    len(summary["disqualified"]), len(summary["needs_reexam"])))
PY
