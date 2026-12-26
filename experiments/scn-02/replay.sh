#!/bin/sh
# SCN-02 (#233) offline replay: run every rule pack's ask/allow/dev samples through the real
# `harness auth check` binary, in a scratch HARNESS_HOME per pack, and run the test suite.
# No network, no model calls, never the real ~/.harness.
#
#   sh experiments/scn-02/replay.sh
#
# Prints one assertable last line: `scn02-replay-ok tests=N/N packs=4 rules=R ask=A allow=L dev=D false_blocks=0`.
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

OUT="$(mktemp "${TMPDIR:-/tmp}/scn02-tests.XXXXXX")"
trap 'rm -f "$OUT"' EXIT

python3 -B "$HERE/tests/test_scn02.py" 2>&1 | tee "$OUT" | grep -E "^(ok - |not ok - |scn02 tests: |scn02 summary )" || true

TESTS_LINE="$(grep '^scn02 tests: ' "$OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'scn02 tests: ([0-9]+)/\1 passed'; then
  echo "scn02-replay-failed reason=tests" >&2
  exit 1
fi
SUMMARY="$(grep '^scn02 summary ' "$OUT" | tail -1 || true)"
if [ -z "$SUMMARY" ]; then
  echo "scn02-replay-failed reason=summary" >&2
  exit 1
fi
if ! printf '%s' "$SUMMARY" | grep -q 'false_blocks=0$'; then
  echo "scn02-replay-failed reason=false_blocks" >&2
  exit 1
fi

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*scn02 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"
METRICS="$(printf '%s' "$SUMMARY" | sed -E 's/^scn02 summary //')"
echo "scn02-replay-ok tests=$TESTS_COUNT $METRICS"
