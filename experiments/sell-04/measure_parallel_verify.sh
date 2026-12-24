#!/bin/sh
# A synthetic model of the pre-fix fixed seat — not a measurement of harness. It never runs
# harness or `make verify`: two scripted workers contend on a modelled seat lock standing for
# the fixed golden replay directory /tmp/harness-golden/<case> that concurrent `make verify`
# runs corrupted before d5cb9de (process-private seats, released in 0.2.1), so the contention
# is reproduced by construction. The real #18 measurement — the full `make verify`, concurrent
# vs serial, with evidence ids — is experiments/rsi-006/results/full-gate-metrics.json.
#
# What it models: the shared-seat contention of #9 (two worktrees running `make verify` at
# once) and the serial control (#18). Each worker holds a machine-wide seat lock and then
# writes its own result file.
#
# The concurrent run is made deterministic without timers: worker A takes the seat and
# keeps it until worker B has been refused the lock at least once (B writes the .b-refused
# marker on its first refused mkdir; A waits for it, at most 10 s, then sleeps
# --seat-seconds and releases). So B always waits, however loaded the machine is. The
# serial control runs A then B with nothing held in between: both acquire at once.
# Results are isolated per commit: each worker writes its own result file and the two
# commits' exits never mix.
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
HELD="$ROOT/seat/.held"
REFUSED="$ROOT/seat/.b-refused"

worker() {  # worker NAME COMMIT [hold-for-b]
  name="$1"; commit="$2"; hold="${3:-}"
  begin=""
  refused=0
  while ! mkdir "$LOCK" 2>/dev/null; do
    [ -n "$begin" ] || begin="$(date +%s)"
    refused=$((refused + 1))
    if [ "$name" = "B" ]; then : > "$REFUSED"; fi
    sleep 0.1
    if [ "$refused" -ge 600 ]; then
      echo "worker $name: seat lock not released" >&2
      exit 1
    fi
  done
  if [ -n "$begin" ]; then
    waited=$(( $(date +%s) - begin ))
  else
    waited=0
  fi
  printf '%s\n' "$name" >> "$ROOT/seat/seat-order.txt"
  printf 'held\n' > "$HELD"
  if [ "$hold" = "hold-for-b" ]; then
    tries=0
    while [ ! -f "$REFUSED" ] && [ "$tries" -lt 200 ]; do
      sleep 0.05
      tries=$((tries + 1))
    done
  fi
  sleep "$SEAT_SECONDS"
  printf 'worker=%s commit=%s exit=0 refused=%s waited_s=%s\n' "$name" "$commit" "$refused" "$waited" > "$ROOT/out/$name.out"
  rm -f "$HELD"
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
    worker A commit-A hold-for-b &
    a_pid=$!
    tries=0
    while [ ! -f "$HELD" ] && kill -0 "$a_pid" 2>/dev/null && [ "$tries" -lt 200 ]; do
      sleep 0.05
      tries=$((tries + 1))
    done
    worker B commit-B &
    b_pid=$!
    wait "$a_pid"
    wait "$b_pid"
  else
    worker A commit-A
    worker B commit-B
  fi
  echo "mode=$mode"
  for name in A B; do
    line="$(cat "$ROOT/out/$name.out")"
    commit="${line#*commit=}"; commit="${commit%% *}"
    waited="${line#*waited_s=}"; waited="${waited%% *}"
    exit_code="${line#*exit=}"; exit_code="${exit_code%% *}"
    echo "worker=$name commit=$commit wait_s=$waited exit=$exit_code result=$ROOT/out/$name.out"
  done
  order="$(tr '\n' ',' < "$ROOT/seat/seat-order.txt" | sed 's/,$//')"
  echo "seat_order=$order"
  a_commit="$(sed -n 's/.*commit=\([^ ]*\).*/\1/p' "$ROOT/out/A.out")"
  b_commit="$(sed -n 's/.*commit=\([^ ]*\).*/\1/p' "$ROOT/out/B.out")"
  a_refused="$(sed -n 's/.*refused=\([0-9]*\).*/\1/p' "$ROOT/out/A.out")"
  b_refused="$(sed -n 's/.*refused=\([0-9]*\).*/\1/p' "$ROOT/out/B.out")"
  a_wait="$(sed -n 's/.*waited_s=\([0-9]*\).*/\1/p' "$ROOT/out/A.out")"
  b_wait="$(sed -n 's/.*waited_s=\([0-9]*\).*/\1/p' "$ROOT/out/B.out")"
  if [ "$a_commit" = commit-A ] && [ "$b_commit" = commit-B ]; then
    echo "distinct_results=yes"
  else
    echo "distinct_results=no"
  fi
  if [ "$mode" = concurrent ]; then
    C_A="$a_refused"; C_B="$b_refused"; CW_A="$a_wait"; CW_B="$b_wait"
  else
    S_A="$a_refused"; S_B="$b_refused"; SW_A="$a_wait"; SW_B="$b_wait"
  fi
}

echo "# SELL-04 #9/#18 shared-seat contention: a synthetic model of the pre-fix fixed seat, not a harness measurement (real #18 numbers: experiments/rsi-006/results/full-gate-metrics.json)"
echo "seat=$ROOT/seat"
echo "seat_seconds=$SEAT_SECONDS"
run_mode concurrent
run_mode serial

contention=no
if { [ "$C_A" -eq 0 ] && [ "$C_B" -ge 1 ]; } || { [ "$C_B" -eq 0 ] && [ "$C_A" -ge 1 ]; }; then
  contention=yes
fi
serial_clean=no
if [ "$S_A" -eq 0 ] && [ "$S_B" -eq 0 ]; then serial_clean=yes; fi
isolated=yes
for f in "$ROOT/out/A.out" "$ROOT/out/B.out"; do
  case "$(cat "$f")" in
    *commit=commit-A*) [ "$f" = "$ROOT/out/A.out" ] || isolated=no ;;
    *commit=commit-B*) [ "$f" = "$ROOT/out/B.out" ] || isolated=no ;;
    *) isolated=no ;;
  esac
done
echo "summary concurrent_wait_s=$CW_A,$CW_B serial_wait_s=$SW_A,$SW_B contention_reproduced=$contention serial_clean=$serial_clean results_isolated=$isolated"
[ "$contention" = yes ] && [ "$serial_clean" = yes ] && [ "$isolated" = yes ]
