#!/bin/sh
# REC-08 (#503) offline replay: hold the committed results with the whole test suite, run the 33
# synthetic counterexamples and the 11 real historical episodes (two readings), recheck
# determinism, and print one assertable last line.
#
#   sh experiments/rec-08/replay.sh
#
# No network, no model calls, no money, never the real ~/.harness. Standard library Python.
# Two things are kept apart on purpose:
#   - the offline replay (synthetic counterexamples + historical record inference): what this
#     script counts in cases= / taken_over= / escalated=;
#   - the isolated real child-process execution (tests/test_rec08.py RealExecutionTests, 10
#     real-process checks): reported as real_child_checks= and never folded into the replay counts.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PYTHON="${PYTHON:-python3}"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rec08-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/rec08-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

REC08_IN_REPLAY=1 "$PYTHON" -B "$HERE/tests/test_rec08.py" >"$TESTS_OUT" 2>&1 || true
grep -E "^(ok - |not ok - |skip - |rec08 tests: )" "$TESTS_OUT" || true
TESTS_LINE="$(grep '^rec08 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rec08 tests: ([0-9]+)/\1 passed'; then
  echo "rec08-replay-failed reason=tests" >&2
  # The whole file, not its tail. The summary above keeps only four line prefixes, so a failing
  # case's traceback -- the lines printed right after its "not ok -" -- never reaches the log. A
  # tail cannot stand in for it: a failure early in the run is further from the end than any fixed
  # number of lines. Measured on 2026-12-28, in CI and again here: "not ok" at line 409, the
  # summary at 453, and `tail -40` four lines short, so rec_08 went red with no reason anywhere.
  cat "$TESTS_OUT" >&2 || true
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rec08 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"

if ! "$PYTHON" -B "$HERE/replay.py" >"$REPLAY_OUT" 2>&1; then
  cat "$REPLAY_OUT" >&2
  echo "rec08-replay-failed reason=replay" >&2
  exit 1
fi
grep -E '^(ok - |not ok - )' "$REPLAY_OUT" || true

SCENARIOS="$(grep -oE 'scenarios=[0-9]+/[0-9]+' "$REPLAY_OUT" | tail -1 | sed 's/^scenarios=/cases=/')"
HOST_TAKEN="$(grep -E '^ok - host_checks ' "$REPLAY_OUT" | tail -1 || true)"
COMMENTS_ESC="$(grep -E '^ok - comments_only ' "$REPLAY_OUT" | tail -1 || true)"
TAKEN_OVER="$(printf '%s' "$HOST_TAKEN" | sed -n 's/.*takeovers=\([0-9]*\).*/\1/p')"
ESCALATED="$(printf '%s' "$COMMENTS_ESC" | sed -n 's/.*escalations=\([0-9]*\).*/\1/p')"
DIGEST="$(grep -oE 'determinism digest=[0-9a-f]+ same=[A-Za-z]+' "$REPLAY_OUT" | tail -1 | sed -E 's/.*same=(.*)/determinism_ok=\1/')"
AUDIT="$(grep -oE 'audit leaked=[0-9]+ parallel_writes=[0-9]+' "$REPLAY_OUT" | tail -1)"
LEAKED="$(printf '%s' "$AUDIT" | sed -n 's/.*leaked=\([0-9]*\).*/\1/p')"
PARALLEL="$(printf '%s' "$AUDIT" | sed -n 's/.*parallel_writes=\([0-9]*\).*/\1/p')"
REAL="$(grep -E '^rec08 real_exec: ' "$TESTS_OUT" | tail -1 | sed -E 's/.*rec08 real_exec: ([0-9]+\/[0-9]+) passed.*/\1/')"
DET="$(printf '%s' "$DIGEST" | sed -n 's/.*determinism_ok=\([A-Za-z]*\).*/\1/p')"

if [ -z "$SCENARIOS" ] || [ -z "$TAKEN_OVER" ] || [ -z "$ESCALATED" ] || [ -z "$LEAKED" ] \
   || [ -z "$PARALLEL" ] || [ -z "$REAL" ]; then
  echo "rec08-replay-failed reason=summary" >&2
  exit 1
fi
case "$DET" in true|True) DET_ON=1 ;; *) DET_ON=0 ;; esac
if [ "$DET_ON" != "1" ] || [ "$LEAKED" != "0" ] || [ "$PARALLEL" != "0" ]; then
  echo "rec08-replay-failed reason=audit" >&2
  exit 1
fi
echo "rec08-replay-ok tests=$TESTS_COUNT $SCENARIOS taken_over=$TAKEN_OVER escalated=$ESCALATED parallel_writes=0 leaked=0 real_child_checks=$REAL determinism=ok"
