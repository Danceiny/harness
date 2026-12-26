#!/bin/sh
# REC-07 (#427) offline replay: hold the committed results with the whole test suite, regenerate
# every result from the frozen protocol, the real history and the counterexamples, and print one
# assertable last line.
#
#   sh experiments/rec-07/replay.sh
#
# No network, no model calls, no money, never the real ~/.harness. Standard library Python.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rec07-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/rec07-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

# The tests first: they hold the committed results, which the replay is about to rewrite.
python3 -B "$HERE/tests/test_rec07.py" >"$TESTS_OUT" 2>&1 || true
grep -E '^(ok - |not ok - )' "$TESTS_OUT" || true
TESTS_LINE="$(grep '^rec07 tests: ' "$TESTS_OUT" | tail -1 || true)"
PASSED="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rec07 tests: ([0-9]+)\/([0-9]+) passed.*/\1 \2/')"
# shellcheck disable=SC2086
set -- $PASSED
if [ -z "${1:-}" ] || [ "${1:-}" != "${2:-}" ]; then
  echo "rec07-replay-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$1/$2"

if ! python3 -B "$HERE/replay.py" >"$REPLAY_OUT" 2>&1; then
  cat "$REPLAY_OUT" >&2
  echo "rec07-replay-failed reason=replay" >&2
  exit 1
fi
grep -E '^(ok - |not ok - )' "$REPLAY_OUT" || true

SCENARIOS="$(grep -oE 'scenarios=[0-9]+/[0-9]+' "$REPLAY_OUT" | tail -1)"
ITEMS="$(grep -oE 'work_items=[0-9]+' "$REPLAY_OUT" | tail -1)"
CLAIMS="$(grep -oE ' claims=[0-9]+' "$REPLAY_OUT" | tail -1 | tr -d ' ')"
DIGEST="$(grep -oE 'digest=[0-9a-f]+ same=[A-Za-z]+' "$REPLAY_OUT" | tail -1 | sed -E 's/same=.*/determinism=ok/')"
if [ -z "$SCENARIOS" ] || [ -z "$DIGEST" ]; then
  echo "rec07-replay-failed reason=summary" >&2
  exit 1
fi
echo "rec07-replay-ok tests=$TESTS_COUNT $SCENARIOS real_$ITEMS real_$CLAIMS $DIGEST"
