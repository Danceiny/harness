#!/bin/sh
# Taste RSI T13 (#153) offline replay: run the whole evolve test suite, run the candidate replay
# (one round, one knob) twice asserting the same digest, run the rollback drill, and print one
# assertable last line.
#
#   sh experiments/taste/evolve/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-evolve-ok tests=N/N rounds=1 knob=<k> decision=<d> auto_adopt=false quality_delta=<x> preference_delta=<x> diversity_delta=<x> cost_usd=<x> real_model_calls=0 rollback_ok=true digest=<12hex>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-evolve-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-evolve-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_evolve.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste evolve tests: )" || true
TESTS_LINE="$(grep '^taste evolve tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste evolve tests: ([0-9]+)/\1 passed'; then
  echo "taste-evolve-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste evolve tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$TESTS_COUNT" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-evolve-failed reason=replay" >&2; exit 1; }
import json
import sys

here, tests_count = sys.argv[1], sys.argv[2]
sys.path.insert(0, here + "/..")
from evolve import corpus, decide, evolve as cli, rounds

kb = corpus.load_knowledge()
r1, d1 = cli.round_drill("filtered-retrieval", kb=kb)
r2, d2 = cli.round_drill("filtered-retrieval", kb=kb)
digest1 = rounds.report_digest(r1)
digest2 = rounds.report_digest(r2)
if digest1 != digest2:
    print("not ok - round digest changed across two replays: %s vs %s" % (digest1[:12], digest2[:12]))
    sys.exit(1)
if not (d1["rollback_ok"] and d2["rollback_ok"]):
    print("not ok - rollback drill failed: %r" % (d1,))
    sys.exit(1)
if d1["restored_sha256"] != d1["base_sha256"] or not d1["live_untouched"]:
    print("not ok - rollback did not restore the base hash")
    sys.exit(1)
if r1["decision"]["auto_adopt"] is not False or r1["decision"]["owner_decision_required"] is not True:
    print("not ok - adopt decision must keep auto_adopt=false and owner_decision_required=true")
    sys.exit(1)
if r1["evaluation"]["cost"]["real_model_calls"] != 0 or r1["evaluation"]["cost"]["real_cost_usd"] != 0.0:
    print("not ok - real model calls/cost must be 0")
    sys.exit(1)
# no-gain candidate keeps the original; the three #21 counterexamples are rejected
nogain = cli.run_named_round("no-gain", kb=kb)
if nogain["decision"]["decision"] != "keep_original" or "no_gain_keep_original" not in nogain["decision"]["refusal_codes"]:
    print("not ok - no-gain candidate did not keep the original")
    sys.exit(1)
for name, code in (("hardcoded-for-sample", "hardcoded_for_sample"),
                   ("skips-verification", "skips_verification"),
                   ("adds-human-burden", "adds_human_burden")):
    ce = cli.run_named_round(name, kb=kb)
    if ce["decision"]["decision"] != "keep_original" or code not in ce["decision"]["refusal_codes"]:
        print("not ok - counterexample %s was not rejected (%s)" % (name, ce["decision"]["refusal_codes"]))
        sys.exit(1)
for name, code in (("cross-style-regression", "cross_style_regression"), ("rule-bloat", "rule_bloat")):
    bad = cli.run_named_round(name, kb=kb)
    if bad["decision"]["decision"] != "keep_original" or code not in bad["decision"]["refusal_codes"]:
        print("not ok - %s was not refused (%s)" % (name, bad["decision"]["refusal_codes"]))
        sys.exit(1)
print("ok - round digest=%s decision=%s rollback_ok=true real_model_calls=0" % (
    digest1[:12], r1["decision"]["decision"]))
print(cli.summary_line(r1, d1, tests=tests_count))
PY
cat "$REPLAY_OUT"
