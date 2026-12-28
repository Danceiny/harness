#!/bin/sh
# REC-01 (#419) offline replay: the test suite, then every fixture through the engine and against
# the expectation written in it, then one assertable last line. Deterministic and offline: no
# network, no wall clock, no notification, no `harness` call, never the real ~/.harness, no Rust
# product code.
#
#   sh experiments/rec-01/replay.sh
#
# The last line is
#   rec01-replay-ok fixtures=K/K events=E accepted=A rejected=R actions=N revoked=V open=O tests=N/N
# and the exit code is 0 only when every test passed and every fixture matched.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PYTHON="${PYTHON:-python3}"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rec01-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/rec01-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

"$PYTHON" -B "$HERE/tests/test_rec01.py" >"$TESTS_OUT" 2>&1 || true
grep -E "^(ok - |not ok - |skip - |rec01 tests: )" "$TESTS_OUT" || true
TESTS_LINE="$(grep '^rec01 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rec01 tests: ([0-9]+)/\1 passed'; then
  echo "rec01-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rec01 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"

if ! "$PYTHON" -B "$HERE/replay.py" >"$REPLAY_OUT" 2>&1; then
  cat "$REPLAY_OUT" >&2
  echo "rec01-replay-failed reason=fixtures" >&2
  exit 1
fi
cat "$REPLAY_OUT"
REPLAY_LINE="$(grep '^rec01-replay-ok ' "$REPLAY_OUT" | tail -1 || true)"
if [ -z "$REPLAY_LINE" ]; then
  echo "rec01-replay-failed reason=no-summary" >&2
  exit 1
fi
printf '%s tests=%s\n' "$REPLAY_LINE" "$TESTS_COUNT"
