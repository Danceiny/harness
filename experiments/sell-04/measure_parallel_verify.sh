#!/bin/sh
# Measure the shared-seat contention of #9 (two worktrees running `make verify` at once)
# and the serial control (#18). Scaled-down reproduction: each worker holds a machine-wide
# seat lock for --seat-seconds (the seat is the fixed golden replay directory
# /tmp/harness-golden/<case> that concurrent `make verify` runs corrupt), then writes its
# own result file. The concurrent run shows the second worker waiting on the lock; the
# serial control shows no wait. Results are isolated per commit: each worker writes its own
# result file and the two commits' exits never mix.
#
# Usage: sh measure_parallel_verify.sh [--seat-seconds N] [--root DIR]
# Prints key=value lines and exits 0 when contention is reproduced and results stay isolated.
set -eu

SEAT_SECONDS=1
ROOT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --seat-seconds) SEAT_SECONDS="$2"; shift 2 ;;
    --root) ROOT="$2"; shift 2 ;;
    *) echo "usage: measure_parallel_verify.sh [--seat-seconds N] [--root DIR]" >&2; exit 2 ;;
  esac
done
if [ -z "$ROOT" ]; then
  ROOT="$(mktemp -d "${TMPDIR:-/tmp}/sell04-measure.XXXXXX")"
fi
mkdir -p "$ROOT/seat" "$ROOT/out"
LOCK="$ROOT/seat/.seat.lock"

wait_text() {  # tenths -> d.t
  printf '%s.%s' "$(( $1 / 10 ))" "$(( $1 % 10 ))"
}

worker() {  # worker NAME COMMIT
  name="$1"; commit="$2"
  tenths=0
  while ! mkdir "$LOCK" 2>/dev/null; do
    sleep 0.1
    tenths=$((tenths + 1))
    if [ "$tenths" -ge 300 ]; then
      echo "worker $name: seat lock not released" >&2
      exit 1
    fi
  done
  printf '%s\n' "$name" >> "$ROOT/seat/seat-order.txt"
  sleep "$SEAT_SECONDS"
  printf 'worker=%s commit=%s exit=0 waited_tenths=%s\n' "$name" "$commit" "$tenths" > "$ROOT/out/$name.out"
  rm -rf "$LOCK"
}

reset_run() {
  rm -rf "$ROOT/seat" "$ROOT/out"
  mkdir -p "$ROOT/seat" "$ROOT/out"
}

run_mode() {  # run_mode MODE
  mode="$1"
  reset_run
  if [ "$mode" = concurrent ]; then
    worker A commit-A &
    worker B commit-B &
    wait
  else
    worker A commit-A
    worker B commit-B
  fi
  echo "mode=$mode"
  for name in A B; do
    line="$(cat "$ROOT/out/$name.out")"
    tenths="${line##*waited_tenths=}"
    commit="${line#*commit=}"; commit="${commit%% *}"
    exit_code="${line#*exit=}"; exit_code="${exit_code%% *}"
    echo "worker=$name commit=$commit wait_s=$(wait_text "$tenths") exit=$exit_code result=$ROOT/out/$name.out"
  done
  order="$(tr '\n' ',' < "$ROOT/seat/seat-order.txt" | sed 's/,$//')"
  echo "seat_order=$order"
  a_commit="$(sed -n 's/.*commit=\([^ ]*\).*/\1/p' "$ROOT/out/A.out")"
  b_commit="$(sed -n 's/.*commit=\([^ ]*\).*/\1/p' "$ROOT/out/B.out")"
  a_wait="$(sed -n 's/.*waited_tenths=\([0-9]*\).*/\1/p' "$ROOT/out/A.out")"
  b_wait="$(sed -n 's/.*waited_tenths=\([0-9]*\).*/\1/p' "$ROOT/out/B.out")"
  if [ "$a_commit" = commit-A ] && [ "$b_commit" = commit-B ]; then
    echo "distinct_results=yes"
  else
    echo "distinct_results=no"
  fi
  CONCURRENT_A="$a_wait"; CONCURRENT_B="$b_wait"
  if [ "$mode" = concurrent ]; then
    C_A="$a_wait"; C_B="$b_wait"
  else
    S_A="$a_wait"; S_B="$b_wait"
  fi
}

echo "# SELL-04 #9/#18 measurement (shared-seat contention, scaled reproduction)"
echo "seat=$ROOT/seat"
echo "seat_seconds=$SEAT_SECONDS"
run_mode concurrent
run_mode serial

contention=no
if { [ "$C_A" -le 1 ] && [ "$C_B" -ge 5 ]; } || { [ "$C_B" -le 1 ] && [ "$C_A" -ge 5 ]; }; then
  contention=yes
fi
serial_clean=no
if [ "$S_A" -le 1 ] && [ "$S_B" -le 1 ]; then serial_clean=yes; fi
isolated=yes
for f in "$ROOT/out/A.out" "$ROOT/out/B.out"; do
  case "$(cat "$f")" in
    *commit=commit-A*) [ "$f" = "$ROOT/out/A.out" ] || isolated=no ;;
    *commit=commit-B*) [ "$f" = "$ROOT/out/B.out" ] || isolated=no ;;
    *) isolated=no ;;
  esac
done
echo "summary concurrent_wait_s=$(wait_text "$C_A"),$(wait_text "$C_B") serial_wait_s=$(wait_text "$S_A"),$(wait_text "$S_B") contention_reproduced=$contention serial_clean=$serial_clean results_isolated=$isolated"
[ "$contention" = yes ] && [ "$serial_clean" = yes ] && [ "$isolated" = yes ]
