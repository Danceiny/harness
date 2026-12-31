#!/bin/sh
# SELL-05 timed trial (issue #36): the ONE reproducible trial action both positioning
# variants point at. No publishing, no customer contact, no telemetry; no account or
# remote is touched. cargo itself may fetch crates when its cache is cold (--locked).
#
# What it does, from a checkout of this repository with a Rust toolchain (1.85+) on PATH:
#   1. builds the golden test binary into a scratch target directory (--locked);
#   2. times the scaled #9/#18 shared-seat contention measurement
#      (experiments/sell-04/measure_parallel_verify.sh: concurrent vs serial control);
#   3. runs two golden_replay lanes at once in one shared scratch TMPDIR and HARNESS_HOME
#      (the fixed code seats each replay under its own $TMPDIR/harness-golden-<pid>-<seq>),
#      and checks that both lanes exit 0 and leave no seat root behind.
#
# Everything lives under one scratch root that is removed on success unless --keep:
# nothing in ~/.harness, the repository, /tmp/harness-golden or the network is touched.
#
# Usage:
#   sh experiments/sell-05/try.sh [--root DIR] [--target DIR] [--keep]
#                                 [--full] [--area NAME] [--seat-seconds N]
#
#   --root DIR        scratch directory to use (must not exist or be empty)
#   --target DIR      cargo target directory (default: <scratch>/target; pass the
#                     repository's target/ to reuse an existing build and skip the cold build)
#   --keep            keep the scratch directory for inspection (rollback: rm -rf <scratch>)
#   --full            run the whole 17-case golden corpus (about 3.5 min warm) instead of
#                     the default golden_setup area (about 8 s warm)
#   --area NAME       golden area to run twice (default: golden_setup)
#   --seat-seconds N  seconds each seat holder keeps the lock in the scaled measurement (default: 1)
#
# Exit codes: 0 expected output seen (prints sell05-try-ok); 1 a step failed; 2 usage or
# precondition. On failure the scratch directory is kept and its logs path is printed.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)

ROOT=""
TARGET=""
AREA="golden_setup"
FULL=0
KEEP=0
SEAT_SECONDS=1
while [ $# -gt 0 ]; do
  case "$1" in
    --root) ROOT="$2"; shift 2 ;;
    --target) TARGET="$2"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    --full) FULL=1; shift ;;
    --area) AREA="$2"; shift 2 ;;
    --seat-seconds) SEAT_SECONDS="$2"; shift 2 ;;
    *) echo "sell05-try: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ "$FULL" = 1 ] && [ "$AREA" != "golden_setup" ]; then
  echo "sell05-try: use either --full or --area NAME, not both" >&2
  exit 2
fi
if [ "$FULL" = 1 ]; then AREA=""; fi

fail() {  # fail STEP REASON
  step="$1"; reason="$2"
  echo "sell05-try-failed step=$step reason=$reason"
  if [ -n "${ROOT:-}" ] && [ -d "${ROOT:-}" ]; then
    echo "logs=$ROOT/logs"
    echo "rollback=rm -rf $ROOT"
  fi
  exit 1
}
precondition() {  # precondition REASON HINT
  echo "sell05-try-failed step=precondition reason=$1 hint=$2" >&2
  exit 2
}

# --- preconditions ---------------------------------------------------------------
cd "$REPO"
if ! command -v "${CARGO:-cargo}" >/dev/null 2>&1; then
  precondition cargo-not-found "install a Rust toolchain (1.85 or later) and put cargo on PATH"
fi
if [ ! -f rust/Cargo.toml ] || [ ! -f experiments/sell-04/measure_parallel_verify.sh ]; then
  precondition not-a-harness-checkout "run this script from a harness checkout (repository root)"
fi
if ! grep -q 'fn private_seat_root' rust/tests/support/mod.rs 2>/dev/null; then
  precondition fix-not-present "this checkout predates the private-seat fix (first in 4c53dae, merged in d5cb9de); check out main at d5cb9de or later"
fi
if ! command -v git >/dev/null 2>&1; then
  precondition git-not-found "git is needed to report the commit under test"
fi
COMMIT=$(git rev-parse --short=12 HEAD 2>/dev/null) || precondition not-a-git-checkout "run inside a git checkout"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' rust/Cargo.toml | head -1)

if [ -z "$ROOT" ]; then
  ROOT=$(mktemp -d "${TMPDIR:-/tmp}/sell05-try.XXXXXX")
else
  case "$ROOT" in
    /*) ;;
    *) ROOT="$(pwd -P)/$ROOT" ;;
  esac
  if [ -e "$ROOT" ] && [ -n "$(ls -A "$ROOT" 2>/dev/null)" ]; then
    precondition root-not-empty "pass a new or empty --root directory"
  fi
  mkdir -p "$ROOT"
fi
if [ -n "$TARGET" ]; then
  case "$TARGET" in
    /*) ;;
    *) TARGET="$REPO/$TARGET" ;;
  esac
else
  TARGET="$ROOT/target"
fi
mkdir -p "$ROOT/home" "$ROOT/tmp" "$ROOT/logs" "$ROOT/seat" "$TARGET"

# Everything the children write goes under the scratch root. (cargo may use its normal
# registry cache under $HOME/.cargo; the golden replay itself runs with a pinned,
# minimal environment inside the scratch directories.)
CARGO_TARGET_DIR="$TARGET"
TMPDIR="$ROOT/tmp"
HARNESS_HOME="$ROOT/home"
GIT_CONFIG_GLOBAL=/dev/null
GIT_CONFIG_NOSYSTEM=1
export CARGO_TARGET_DIR TMPDIR HARNESS_HOME GIT_CONFIG_GLOBAL GIT_CONFIG_NOSYSTEM

now() { date +%s; }
START=$(now)

echo "# SELL-05 trial (no publishing, no customer contact, no telemetry; scratch HOME, TMPDIR and cargo target; nothing touches ~/.harness)"
echo "commit=$COMMIT version=$VERSION fix=private-seat-roots"
echo "scratch=$ROOT"

# --- step 1: build the golden test binary (locked) -------------------------------
T0=$(now)
if ! (cd "$REPO/rust" && "${CARGO:-cargo}" test --locked --test golden --no-run --color never) > "$ROOT/logs/build.log" 2>&1; then
  fail build build-failed
fi
# As in scripts/rust-test.sh, run the test program Cargo just built. A second Cargo
# invocation could unlink the CLI while the other lane is starting it on macOS.
GOLDEN=$(sed -n 's/^ *Executable tests\/golden\.rs (\(.*\))$/\1/p' "$ROOT/logs/build.log")
(cd "$REPO/rust" && [ -x "$GOLDEN" ]) || fail build missing-test-program
T1=$(now)
BUILD_S=$((T1 - T0))
echo "step=build build_s=$BUILD_S log=$ROOT/logs/build.log"

# --- step 2: scaled #9/#18 shared-seat contention (deterministic, no timers) ------
T0=$(now)
if ! sh "$HERE/../sell-04/measure_parallel_verify.sh" --seat-seconds "$SEAT_SECONDS" --root "$ROOT/seat" > "$ROOT/logs/seat.log" 2>&1; then
  fail seat_contention measurement-failed
fi
T1=$(now)
SEAT_S=$((T1 - T0))
SUMMARY=$(grep '^summary ' "$ROOT/logs/seat.log" | tail -1 || true)
CONTENTION=$(printf '%s\n' "$SUMMARY" | sed -n 's/.*contention_reproduced=\([a-z]*\).*/\1/p')
SERIAL_CLEAN=$(printf '%s\n' "$SUMMARY" | sed -n 's/.*serial_clean=\([a-z]*\).*/\1/p')
ISOLATED=$(printf '%s\n' "$SUMMARY" | sed -n 's/.*results_isolated=\([a-z]*\).*/\1/p')
CONC_WAIT=$(printf '%s\n' "$SUMMARY" | sed -n 's/.*concurrent_wait_s=\([0-9,]*\).*/\1/p')
SERIAL_WAIT=$(printf '%s\n' "$SUMMARY" | sed -n 's/.*serial_wait_s=\([0-9,]*\).*/\1/p')
if [ "$CONTENTION" != "yes" ] || [ "$SERIAL_CLEAN" != "yes" ] || [ "$ISOLATED" != "yes" ]; then
  fail seat_contention unexpected-summary
fi
echo "step=seat_contention seat_s=$SEAT_S concurrent_wait_s=$CONC_WAIT serial_wait_s=$SERIAL_WAIT contention_reproduced=$CONTENTION serial_clean=$SERIAL_CLEAN results_isolated=$ISOLATED"

# --- step 3: two golden lanes at once on the fixed code ----------------------------
if [ -n "$AREA" ]; then
  EXPECTED_PASSED=1
  AREA_LABEL="$AREA"
else
  EXPECTED_PASSED=17
  AREA_LABEL="all"
fi

run_lane() {  # run_lane NAME
  lane="$1"
  s=$(now)
  rc=0
  if [ -n "$AREA" ]; then
    (cd "$REPO/rust" && "$GOLDEN" "$AREA") > "$ROOT/logs/$lane.log" 2>&1 || rc=$?
  else
    (cd "$REPO/rust" && "$GOLDEN") > "$ROOT/logs/$lane.log" 2>&1 || rc=$?
  fi
  e=$(now)
  echo "$rc" > "$ROOT/logs/$lane.exit"
  echo "$((e - s))" > "$ROOT/logs/$lane.seconds"
  return 0
}

T0=$(now)
run_lane lane-a &
PA=$!
run_lane lane-b &
PB=$!
wait "$PA" 2>/dev/null || true
wait "$PB" 2>/dev/null || true
T1=$(now)
WALL_S=$((T1 - T0))

LANE_A_EXIT=$(cat "$ROOT/logs/lane-a.exit" 2>/dev/null || echo missing)
LANE_B_EXIT=$(cat "$ROOT/logs/lane-b.exit" 2>/dev/null || echo missing)
LANE_A_S=$(cat "$ROOT/logs/lane-a.seconds" 2>/dev/null || echo "?")
LANE_B_S=$(cat "$ROOT/logs/lane-b.seconds" 2>/dev/null || echo "?")
if [ "$LANE_A_EXIT" != "0" ] || [ "$LANE_B_EXIT" != "0" ]; then
  fail concurrent_golden lane-failed
fi

passed_in() {  # passed_in LOG
  grep -o '[0-9][0-9]* passed' "$1" 2>/dev/null | tail -1 | awk '{print $1}'
}
A_PASSED=$(passed_in "$ROOT/logs/lane-a.log")
B_PASSED=$(passed_in "$ROOT/logs/lane-b.log")
if [ "${A_PASSED:-0}" != "$EXPECTED_PASSED" ] || [ "${B_PASSED:-0}" != "$EXPECTED_PASSED" ]; then
  fail concurrent_golden unexpected-pass-count
fi
if ! grep -q 'test result: ok' "$ROOT/logs/lane-a.log" || ! grep -q 'test result: ok' "$ROOT/logs/lane-b.log"; then
  fail concurrent_golden no-ok-summary
fi

LEFTOVERS=$(ls -A "$ROOT/tmp" 2>/dev/null | grep -c '^harness-golden' || true)
LEFTOVERS=${LEFTOVERS:-0}
if [ "$LEFTOVERS" != "0" ]; then
  fail concurrent_golden leftover-seat-roots
fi
echo "step=concurrent_golden area=$AREA_LABEL wall_s=$WALL_S lane_a_exit=$LANE_A_EXIT lane_b_exit=$LANE_B_EXIT lane_a_s=$LANE_A_S lane_b_s=$LANE_B_S passed_per_lane=$EXPECTED_PASSED leftover_seat_roots=$LEFTOVERS"

TOTAL_S=$(( $(now) - START ))
echo "timings total_s=$TOTAL_S build_s=$BUILD_S seat_s=$SEAT_S concurrent_golden_wall_s=$WALL_S"
if [ "$KEEP" = 1 ]; then
  echo "scratch_kept=yes rollback=rm -rf $ROOT"
else
  rm -rf "$ROOT"
  echo "scratch_cleaned=yes"
fi
echo "sell05-try-ok"
exit 0
