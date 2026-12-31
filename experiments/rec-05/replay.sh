#!/bin/sh
# REC-05 (#423) offline replay: the test suite, every fixture and scenario against the
# expectations written into them, and the reference host run on its own over the two scenarios,
# with one assertable last line. Deterministic and offline: no network, no wall clock, no
# notification, no `harness` call, never the real ~/.harness, no Rust product code.
#
#   sh experiments/rec-05/replay.sh
#
# Along the way it prints, among the ok lines,
#   rec05-follow-ok events=99 starts=25 dones=25 violations=0 overtakes=7 after_promotion=0
#   rec05-follow-ok events=36 starts=9 dones=9 violations=0 overtakes=1 after_promotion=0
# and the last line is
#   rec05-replay-ok fixtures=17/17 steps=26 scenarios=2/2 events=121 accepted=108 rejected=13 \
#       units=40 merged=4 tests=82/82
# with the exit code 0 only when every test passed, every fixture and scenario matched, and the
# replay baseline (`fixtures/`, `scenarios/`, `results/` and `policy.json`, held by
# `results/baseline.json` by path and SHA-256) was the same before and after the run. The replay
# tests hold a rewrite, an addition, a deletion and a rename to a failure naming the path; only
# `python3 -B replay.py --update SAMPLE` writes, and only the named sample's result.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PYTHON="${PYTHON:-python3}"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rec05-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/rec05-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

"$PYTHON" -B "$HERE/tests/test_rec05.py" >"$TESTS_OUT" 2>&1 || true
grep -E "^(ok - |not ok - |skip - |rec05 tests: )" "$TESTS_OUT" || true
TESTS_LINE="$(grep '^rec05 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rec05 tests: ([0-9]+)/\1 passed'; then
  echo "rec05-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rec05 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"

if ! "$PYTHON" -B "$HERE/replay.py" >"$REPLAY_OUT" 2>&1; then
  cat "$REPLAY_OUT" >&2
  echo "rec05-replay-failed reason=fixtures" >&2
  exit 1
fi
cat "$REPLAY_OUT"
REPLAY_LINE="$(grep '^rec05-replay-ok ' "$REPLAY_OUT" | tail -1 || true)"
if [ -z "$REPLAY_LINE" ]; then
  echo "rec05-replay-failed reason=no-summary" >&2
  exit 1
fi

# The reference host, run on its own: the two closed loops the plan's promises were checked in.
for name in flood burst; do
  "$PYTHON" -B "$HERE/follow.py" "$HERE/scenarios/$name.json" --quiet
done

printf '%s tests=%s\n' "$REPLAY_LINE" "$TESTS_COUNT"
