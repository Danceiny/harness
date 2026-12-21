#!/bin/sh
# RSI-002: one command to rerun the whole comparison — build the three arm binaries, run
# `harness rsi compare` on the plan (3 arms × 2 runs), and copy a path-sanitised report into
# experiments/rsi-002/results/.
#
# Usage: sh experiments/rsi-002/run.sh [out-dir]
#   out-dir defaults to a fresh mktemp directory; the raw report, per-run records and streams
#   stay there. Set HARNESS_BIN to the compare binary (default: <repo>/target/debug/harness).
# Never touches the caller's real ~/.harness: the compare command is given a scratch
# HARNESS_HOME, and every arm run gets its own HOME, HARNESS_HOME and working copy.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
OUT=${1:-$(mktemp -d "${TMPDIR:-/tmp}/rsi-002-compare.XXXXXX")}
BIN=${HARNESS_BIN:-$REPO/target/debug/harness}
if [ ! -x "$BIN" ]; then
  echo "harness binary not found at $BIN — build it first (cd rust && cargo build --locked --bin harness) or set HARNESS_BIN" >&2
  exit 1
fi
mkdir -p "$OUT"
sh "$HERE/build-bins.sh" "$OUT/build"
CALLER_HOME=${HARNESS_HOME:-}
SCRATCH_HOME=$(mktemp -d "${TMPDIR:-/tmp}/rsi-002-home.XXXXXX")
trap 'rm -rf "$SCRATCH_HOME"' EXIT HUP INT TERM
set +e
(
  cd "$REPO"
  env -u HARNESS_NOW HARNESS_HOME="$SCRATCH_HOME" "$BIN" rsi compare \
    --plan "$HERE/plan/rsi-002-owner-map.plan.json" \
    --bins "$HERE/bins" \
    --out "$OUT"
)
CODE=$?
set -e
if [ -f "$OUT/report.json" ]; then
  python3 "$HERE/sanitize_report.py" "$OUT/report.json" "$HERE/results/report.json" \
    && echo "sanitised report: $HERE/results/report.json"
fi
echo "raw report and per-run records: $OUT"
exit $CODE
