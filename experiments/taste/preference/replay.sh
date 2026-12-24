#!/bin/sh
# Taste RSI T08 (#148) offline replay: run the preference test suite, then replay the synthetic
# sample scenario (two users, two projects, a public sample) through the store and the CLI and
# print one assertable last line.
#
#   sh experiments/taste/preference/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-preference-ok tests=N/N scenarios=K digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
OUT="$(mktemp "${TMPDIR:-/tmp}/taste-preference-replay.XXXXXX")"
trap 'rm -f "$OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/replay.py" >"$OUT" 2>&1 && STATUS=0 || STATUS=$?
cat "$OUT"
if [ "$STATUS" != 0 ]; then
  echo "taste-preference-failed reason=replay" >&2
  exit 1
fi
if ! grep -qE '^taste-preference-ok tests=([0-9]+)/\1 scenarios=[0-9]+ digest=[0-9a-f]+$' "$OUT"; then
  echo "taste-preference-failed reason=summary" >&2
  exit 1
fi
