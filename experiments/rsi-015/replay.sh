#!/bin/sh
# RSI-015 (#90) offline replay: run the whole test suite, the three-schedule demonstration on the
# real harness binary with a fixed clock, and the schema checks. One assertable last line.
#
#   sh experiments/rsi-015/replay.sh
#
# No network, no model calls, never the real ~/.harness. The demo uses a scratch HARNESS_HOME and
# a scratch HOME; simulated usage is reported separately from measured ledger numbers.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ -x "$BIN" ]; then
  export HARNESS_BIN="$BIN"
fi

# The loop points HOME at its scratch home; keep the real rustup/cargo toolchain visible so the
# reverify arm builds of the demonstration find cargo.
if [ -z "${RUSTUP_HOME:-}" ] && [ -d "${HOME:-}/.rustup" ]; then
  export RUSTUP_HOME="$HOME/.rustup"
fi
if [ -z "${CARGO_HOME:-}" ] && [ -d "${HOME:-}/.cargo" ]; then
  export CARGO_HOME="$HOME/.cargo"
fi
if ! command -v cargo >/dev/null 2>&1 && [ -d "${CARGO_HOME:-}/bin" ]; then
  PATH="$CARGO_HOME/bin:$PATH"
  export PATH
fi

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi015-tests.XXXXXX")"
DEMO_OUT="$(mktemp "${TMPDIR:-/tmp}/rsi015-demo.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$DEMO_OUT"' EXIT

python3 "$HERE/tests/test_selection.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |rsi015 tests: )" || true
TESTS_LINE="$(grep '^rsi015 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rsi015 tests: ([0-9]+)/\1 passed'; then
  echo "rsi015-replay-failed reason=tests" >&2
  grep '^not ok - ' "$TESTS_OUT" | head -20 >&2 || true
  exit 1
fi

# The three-schedule demonstration writes results/report.json (harness.rsi015.report/v1).
python3 "$HERE/demo.py" --out "$HERE/results/report.json" 2>&1 | tee "$DEMO_OUT" \
  | grep -E "^(ok - |not ok - |totals: |rsi015-demo-ok )" || true
if ! grep -q '^rsi015-demo-ok schedules=3 pilot=pilot_complete$' "$DEMO_OUT"; then
  echo "rsi015-replay-failed reason=demo" >&2
  grep '^not ok - ' "$DEMO_OUT" | head -20 >&2 || true
  exit 1
fi

python3 "$HERE/schema_check.py" mapping.schema.json "$HERE/samples/mapping.json" | tee "$DEMO_OUT.schema" | grep -E "^(ok - |not ok - )" || true
if ! grep -q '^ok - .*matches harness.rsi015.mapping/v1$' "$DEMO_OUT.schema"; then
  echo "rsi015-replay-failed reason=mapping-schema" >&2
  exit 1
fi
python3 "$HERE/schema_check.py" report.schema.json "$HERE/results/report.json" | tee "$DEMO_OUT.schema2" | grep -E "^(ok - |not ok - )" || true
if ! grep -q '^ok - .*matches harness.rsi015.report/v1$' "$DEMO_OUT.schema2"; then
  echo "rsi015-replay-failed reason=report-schema" >&2
  exit 1
fi
rm -f "$DEMO_OUT.schema" "$DEMO_OUT.schema2"

python3 - "$HERE/results/report.json" <<'PY'
import json, sys
report = json.load(open(sys.argv[1], encoding="utf-8"))
problems = []
totals = report["totals"]
if totals["rounds_started"] != 2:
    problems.append("rounds_started %r != 2" % totals["rounds_started"])
if totals["reservations"] != 4:
    problems.append("reservations %r != 4" % totals["reservations"])
if totals["settled_tokens"] != 54400:
    problems.append("settled_tokens %r != 54400" % totals["settled_tokens"])
if totals["settled_cost_micro"] != 240000:
    problems.append("settled_cost_micro %r != 240000" % totals["settled_cost_micro"])
if totals["effective_deliveries"] != 2:
    problems.append("effective_deliveries %r != 2" % totals["effective_deliveries"])
if totals["human_minutes"] != 0.0:
    problems.append("human_minutes %r != 0.0" % totals["human_minutes"])
by = {s["schedule"]: s for s in report["schedules"]}
if len(by) != 3:
    problems.append("schedules %r != 3" % len(by))
for n in (1, 2, 3):
    if by[n]["at"] != {1: "2026-12-23T00:00:00Z", 2: "2026-12-23T12:00:00Z", 3: "2026-12-24T00:30:00Z"}[n]:
        problems.append("schedule %d at %r" % (n, by[n]["at"]))
if by[1]["decisions"][0]["selected"] != "cand_rsi015_b":
    problems.append("schedule 1 did not select B")
if by[2]["decisions"][0]["selected"] is not None or by[2]["decisions"][0]["stop_reason"] != "deferred":
    problems.append("schedule 2 must stop deferred with no selection")
if by[2]["reservations"] or by[2]["settlements"]:
    problems.append("schedule 2 must have no reservation")
if by[3]["decisions"][0]["selected"] != "cand_rsi015_a":
    problems.append("schedule 3 did not select A")
if [r["call_id"] for r in by[3]["reservations"]] != ["rsi-015-a:candidate", "rsi-015-a:compare"]:
    problems.append("schedule 3 reservations %r" % [r["call_id"] for r in by[3]["reservations"]])
if report["pilot"]["final_status"] != "pilot_complete":
    problems.append("pilot final_status %r" % report["pilot"]["final_status"])
if [a["attempt"] for a in report["pilot"]["attempts"]] != [1, 2]:
    problems.append("pilot attempts %r" % report["pilot"]["attempts"])
if problems:
    for problem in problems:
        print("not ok - report: %s" % problem)
    sys.exit(1)
print("ok - report totals: rounds_started=2 reservations=4 settled_tokens=54400 settled_cost_micro=240000 effective_deliveries=2 human_minutes=0.0")
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rsi015 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
echo "rsi015-replay-ok tests=$TESTS_COUNT schedules=3 pilot=pilot_complete"
