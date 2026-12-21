#!/bin/sh
# RSI-007 offline fixture: exercises the whole Gear ACE adapter with NO network, NO model call
# and NO cargo build, then compares it with a direct proposal on the same toy batch.
#
# SIMULATED. The three "tasks" are toy checks over the playbook text (adapter/fixture_grade.py:
# does the text contain a phrase?). Nothing here measures a real task or a real model; the
# fixture proves the adapter wiring — Gear ACE state machine -> candidate -> `harness rsi check`.
#
# Usage: sh experiments/rsi-007/fixture/run_fixture.sh [OUT_DIR]
#   OUT_DIR defaults to experiments/rsi-007/results/fixture (committed fixture output).
# Needs: a built harness binary (cd rust && cargo build --locked --bin harness) and python3.
# Gear is OPTIONAL: when the pinned Gear 0.2.5 package is importable (GEAR_PYTHONPATH, or a
# checkout at /tmp/rsi007-gear-pin/gear/python; see adapter/install_gear.sh) the fixture drives
# the real gear.algorithms.ace.ACE state machine; without Gear it runs the builtin pure-stdlib
# ACE-shaped stand-in and labels the run "builtin-fixture". Either way the fixture is SIMULATED
# and never presented as a measured Gear run. RSI007_NO_GEAR=1 forces the no-Gear path.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
EXP=$(cd "$HERE/.." && pwd)
REPO=$(cd "$EXP/../.." && pwd)
OUT=${1:-$EXP/results/fixture}
BIN=${HARNESS_BIN:-$REPO/target/debug/harness}
if [ ! -x "$BIN" ]; then
  echo "harness binary not found at $BIN — build it first: (cd rust && cargo build --locked --bin harness)" >&2
  exit 1
fi
GEAR_PY=""
if [ "${RSI007_NO_GEAR:-}" != "1" ]; then
  GEAR_PY=${GEAR_PYTHONPATH:-}
  if [ -z "$GEAR_PY" ] && [ -d /tmp/rsi007-gear-pin/gear/python ]; then
    GEAR_PY=/tmp/rsi007-gear-pin/gear/python
  fi
fi
if [ -n "$GEAR_PY" ]; then
  export PYTHONPATH="$GEAR_PY"
else
  unset PYTHONPATH 2>/dev/null || true
fi
rm -rf "$OUT"
mkdir -p "$OUT/shared/harness" "$OUT/shared/user"
SCRATCH_HOME="$OUT/shared/harness"
SCRATCH_USER="$OUT/shared/user"
dash_gear_root=""
if [ -n "$GEAR_PY" ]; then dash_gear_root="--gear-python-root $GEAR_PY"; fi
python3 "$EXP/adapter/gear_ace_adapter.py" --mode fixture --baseline-only \
  --out "$OUT/baseline" --harness "$BIN" --harness-home "$SCRATCH_HOME" --user-home "$SCRATCH_USER"
python3 "$EXP/adapter/direct_proposal.py" --out "$OUT/direct" \
  --harness "$BIN" --harness-home "$SCRATCH_HOME" --user-home "$SCRATCH_USER" \
  --baseline-report "$OUT/baseline/report.json" --eval-mode fixture \
  --fixture-delta "$HERE/direct-delta.json"
# shellcheck disable=SC2086
python3 "$EXP/adapter/gear_ace_adapter.py" --mode fixture --out "$OUT/ace" \
  --harness "$BIN" --harness-home "$SCRATCH_HOME" --user-home "$SCRATCH_USER" \
  --baseline-report "$OUT/baseline/report.json" $dash_gear_root
python3 "$EXP/adapter/compare.py" --baseline-report "$OUT/baseline/report.json" \
  --direct-report "$OUT/direct/report.json" --ace-report "$OUT/ace/report.json" \
  --out "$OUT" --simulated
echo "fixture comparison written to $OUT/comparison.md (SIMULATED)"
