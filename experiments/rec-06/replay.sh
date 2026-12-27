#!/bin/sh
# REC-06 (#424) offline replay: the test suite, then every sample through the judge against the
# expectation written in it, then one assertable last line. Deterministic and offline: no network,
# no wall clock in the judge, no `harness` call, never the real ~/.harness, no Rust product code.
#
#   sh experiments/rec-06/replay.sh
#
# The last line is
#   rec06-replay-ok samples=N accepted=A refused=R unjudged=U counterexamples=C tests=N/N
# and the exit code is 0 only when every test passed and every sample decided as it says.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PY="${PYTHON:-python3}"

if ! TESTS_OUT="$("$PY" -B "$HERE/tests/test_rec06.py")"; then
  printf '%s\n' "$TESTS_OUT"
  echo "rec06-replay-failed reason=tests" >&2
  exit 1
fi
printf '%s\n' "$TESTS_OUT" | grep -E '^(ok - |not ok - |skip - )' || true
TESTS_LINE="$(printf '%s\n' "$TESTS_OUT" | grep '^rec06 tests: ' || true)"
passed="$(printf '%s' "$TESTS_LINE" | sed -n 's/^rec06 tests: \([0-9]*\)\/\([0-9]*\) passed$/\1/p')"
total="$(printf '%s' "$TESTS_LINE" | sed -n 's/^rec06 tests: \([0-9]*\)\/\([0-9]*\) passed$/\2/p')"
if [ -z "$passed" ] || [ "$passed" != "$total" ]; then
  echo "rec06-replay-failed reason=tests" >&2
  exit 1
fi

if ! REPLAY_OUT="$("$PY" -B "$HERE/replay.py")"; then
  printf '%s\n' "$REPLAY_OUT" >&2
  echo "rec06-replay-failed reason=samples" >&2
  exit 1
fi
printf '%s\n' "$REPLAY_OUT"
REPLAY_LINE="$(printf '%s\n' "$REPLAY_OUT" | grep '^rec06-replay-ok ' | tail -1 || true)"
if [ -z "$REPLAY_LINE" ]; then
  echo "rec06-replay-failed reason=no-summary" >&2
  exit 1
fi
printf '%s tests=%s/%s\n' "$REPLAY_LINE" "$passed" "$total"
