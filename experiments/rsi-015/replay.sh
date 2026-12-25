#!/bin/sh
# RSI-015 (#90) offline replay: regenerate the three-scheduling demo results from the frozen
# samples, run the whole test suite, and print one assertable last line.
#
#   sh experiments/rsi-015/replay.sh                      # regenerate the shipped results/
#   RSI015_OUT=<dir> sh experiments/rsi-015/replay.sh      # write there and compare with results/
#
# It also replays every real pending case in `cases/` through the policy (#22/RSI-005's three
# rounds, the spend roadmap #14 names, and #20/RSI-002's round 2).
#
# With RSI015_OUT set the tracked `results/` is only read: the demo writes into that directory and
# the replay fails if what it produced differs from the shipped results. That is how
# `rust/tests/rsi_015.rs` runs it, so `make verify` never rewrites tracked files.
#
# No network, no model calls, no money, never the real ~/.harness. The demo and the real-binary
# test call the local harness binary (HARNESS_BIN or target/debug/harness) in a scratch home.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
RESULTS="$HERE/results"
OUT="${RSI015_OUT:-$RESULTS}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ -x "$BIN" ]; then
  export HARNESS_BIN="$BIN"
fi

python3 "$HERE/policy.py" check-mapping --mapping "$HERE/samples/mapping.json" >/dev/null

mkdir -p "$OUT"
python3 "$HERE/demo.py" --binary "$BIN" --out "$OUT" --samples "$HERE/samples" >/dev/null

# Every real pending case through the policy as it stands: #22/RSI-005's three rounds (the spend
# roadmap #14 names) and #20/RSI-002's round 2. Each prints its own `ok - ` lines and a
# `rsi015-case-ok ` line; nothing is reserved and nothing is spent.
CASE_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi015-case.XXXXXX")"
python3 "$HERE/case.py" --binary "$BIN" --all --out "$OUT/cases" | tee "$CASE_OUT"
CASES=0
for case_id in rsi-005-three-rounds rsi-002-round-2; do
  if grep -q "^rsi015-case-ok case=$case_id timing=pilot policy=authorization_required reserved=0$" "$CASE_OUT"; then
    CASES=$((CASES + 1))
  else
    rm -f "$CASE_OUT"
    echo "rsi015-replay-failed reason=case:$case_id" >&2
    exit 1
  fi
done
rm -f "$CASE_OUT"

if [ "$OUT" != "$RESULTS" ]; then
  if ! diff -ru "$RESULTS" "$OUT"; then
    echo "rsi015-replay-failed reason=results-differ (regenerate with: python3 experiments/rsi-015/demo.py --out experiments/rsi-015/results)" >&2
    exit 1
  fi
  echo "ok - regenerated results match the shipped experiments/rsi-015/results byte for byte"
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi015-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
python3 "$HERE/tests/test_rsi015.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |rsi015 tests: )" || true
TESTS_LINE="$(grep '^rsi015 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rsi015 tests: ([0-9]+)/\1 passed'; then
  echo "rsi015-replay-failed reason=tests" >&2
  exit 1
fi

python3 - "$OUT" <<'PY'
import json, sys
out = sys.argv[1]
summary = json.load(open(out + "/summary.json", encoding="utf-8"))
problems = []
if summary.get("schema") != "harness.rsi015.demo/v1":
    problems.append("bad summary schema")
if not summary.get("all_ok"):
    problems.append("demo checks failed: %r" % {k: v for k, v in summary.get("checks", {}).items() if not v})
s = {row["scheduling"]: row for row in summary.get("schedulings", [])}
s1, s2, s3, s4 = s.get("s1"), s.get("s2"), s.get("s3"), s.get("s4")
if not s1 or s1["decision_outcome"] != "selected" or s1["selected"]["candidate_id"] != summary["protocol"]["candidate_b"]:
    problems.append("s1: A was not deferred with B started")
if not s2 or s2["decision_outcome"] == "selected" or (s2.get("next_review") or {}).get("owner") != summary["protocol"]["owner"]:
    problems.append("s2: no-evidence scheduling did not report the next review/owner")
if not s3 or (s3.get("selected") or {}).get("candidate_id") != summary["protocol"]["candidate_a"]:
    problems.append("s3: A did not start after re-review passed")
if not s4 or s4["decision_outcome"] == "selected":
    problems.append("s4: duplicate trigger started something")
# Results are shipped text: no machine-specific absolute paths.
for path in [out + "/summary.json"]:
    text = open(path, encoding="utf-8").read()
    if "/Users/" in text or "/private/tmp/" in text:
        problems.append("absolute machine path in %s" % path)
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - s1 deferred=%s started=%s tokens=%d" % (
    summary["protocol"]["candidate_a"], s1["selected"]["candidate_id"], s1["reconcile_after"]["committed_tokens"]))
print("ok - s2 outcome=%s next_review=%s owner=%s signal=%s" % (
    s2["decision_outcome"], s2["next_review"]["at"], s2["next_review"]["owner"], s2["next_review"]["signal"]))
print("ok - s3 started=%s via=%s tokens=%d" % (
    s3["selected"]["candidate_id"], s3["selected"]["via"], s3["reconcile_after"]["committed_tokens"]))
print("ok - s4 outcome=%s tokens=%d" % (s4["decision_outcome"], s4["reconcile_after"]["committed_tokens"]))
print("ok - effective_deliveries=%s (measured from the ledger; no candidate reverified in this demo)" % (
    s4["reconcile_after"]["effective_deliveries"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rsi015 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
echo "rsi015-replay-ok tests=$TESTS_COUNT schedulings=4 cases=$CASES all_ok=true"
