#!/bin/sh
# ECO-02 replay (issue #91): offline, synthetic, scratch-only.
# Runs the shared-adapter rehearsal (worker 1 Gemini CLI, worker 2 OpenCode on the same task
# handed over halfway), then the offline checks on the committed artifacts, then the tests.
# Nothing touches the real ~/.harness or any real agent-tool settings; the whole rehearsal lives
# under one mktemp directory (removed on success, kept on failure).
#
# Usage: sh experiments/eco-02/replay_eco02.sh [--harness-bin PATH] [--keep]
#
# Exit 0 when every step passes; prints a final line starting `eco02-replay-ok`.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
HARNESS_BIN=""
KEEP=0
while [ $# -gt 0 ]; do
  case "$1" in
    --harness-bin) HARNESS_BIN="$2"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    *) echo "replay_eco02: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ -z "$HARNESS_BIN" ]; then HARNESS_BIN="$REPO/target/debug/harness"; fi
if [ ! -x "$HARNESS_BIN" ]; then
  echo "replay_eco02: harness binary not found at $HARNESS_BIN" >&2
  echo "  build it: (cd rust && cargo build --locked --bin harness)" >&2
  exit 2
fi
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/eco02-replay.XXXXXX")"
RESULTS="$SCRATCH/results"
cleanup() {
  if [ "$KEEP" = 0 ] && [ -d "$SCRATCH" ]; then rm -rf "$SCRATCH"; fi
}
trap cleanup EXIT

echo "step=drill"
DRILL_OUT="$(python3 "$HERE/run.py" --harness-bin "$HARNESS_BIN" --scratch "$SCRATCH/machine" --results "$RESULTS")"
echo "$DRILL_OUT"
printf '%s\n' "$DRILL_OUT" | tail -1 | grep -q '^eco02-drill-ok ' || { echo "replay_eco02: drill did not report ok" >&2; exit 1; }

echo "step=checks"
python3 "$HERE/check_results.py" --results "$RESULTS"

echo "step=tests"
ECO02_HARNESS_BIN="$HARNESS_BIN" ECO02_DRILL_RESULTS="$RESULTS" ECO02_SKIP_RERUN=1 python3 "$HERE/test_eco02.py"

echo "eco02-replay-ok $(printf '%s\n' "$DRILL_OUT" | tail -1) scratch=$SCRATCH"
if [ "$KEEP" = 1 ]; then echo "kept=$SCRATCH"; fi
