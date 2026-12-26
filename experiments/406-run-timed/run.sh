#!/bin/sh
# Measure where `util::run_timed`'s overshoot goes (issue #406), and what the candidate recovers, on an idle
# machine and under the load the issue reports: 32 busy loops on 4 cores, 40 concurrent callers.
#
#   sh run.sh <out-directory> [repo]
#
# Both variants run back to back under the same load, so the comparison is not across two machines or two
# moments. Writes `rows.csv`. Offline; reads no harness home; makes no model call.
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
out=${1:-$here/results}
repo=${2:-$(cd "$here/../.." && pwd -P)}
mkdir -p "$out"

rustc -O --edition 2021 "$here/probe.rs" -o "$out/probe"

echo 'arm,variant,child,budget_ms,threads,outcome,total_us,overshoot_us,spawn_only_us,threads_us,wait_us,kill_us,reap_us,join_us,teardown_us,late_us' >"$out/rows.csv"

load_pids=''
start_load() {
    i=0
    while [ "$i" -lt "$1" ]; do
        sh -c 'while :; do :; done' &
        load_pids="$load_pids $!"
        i=$((i + 1))
    done
}
stop_load() {
    [ -z "$load_pids" ] || kill $load_pids 2>/dev/null || true
    load_pids=''
    wait 2>/dev/null || true
}
trap 'stop_load' EXIT INT TERM

arm() { # <arm> <child> <budget_ms> <threads> <iters>; both variants interleaved in each worker
    printf 'arm %-7s child=%-5s budget=%-5s threads=%-3s iters=%s\n' "$1" "$2" "$3" "$4" "$5" >&2
    "$out/probe" "$1" both "$2" "$3" "$4" "$5" "$repo" >>"$out/rows.csv"
}

# --- idle: the floor each cost has when nothing competes ------------------------------------------------
# Budgets that are a multiple of the 5 ms sleep hide the polling granularity (the sleeps land on the
# deadline); 1 ms, 47 ms and 303 ms are there because a real caller's remaining budget is never aligned.
arm idle hang 0 1 300
arm idle hang 1 1 300
arm idle hang 10 1 300
arm idle hang 47 1 200
arm idle hang 50 1 200
arm idle hang 300 1 100
arm idle hang 303 1 100
arm idle hang 3000 1 20
arm idle quick 300 1 400
arm idle git 47 1 200
arm idle git 300 1 200

# --- loaded: 32 busy loops on 4 cores, 40 concurrent callers --------------------------------------------
start_load 32
sleep 2
arm loaded hang 0 40 40
arm loaded hang 1 40 40
arm loaded hang 10 40 40
arm loaded hang 47 40 40
arm loaded hang 50 40 40
arm loaded hang 300 40 20
arm loaded hang 303 40 20
arm loaded hang 3000 40 5
arm loaded quick 300 40 40
arm loaded git 47 40 40
arm loaded git 300 40 40
arm loaded git 3000 40 10
stop_load

echo "rows: $(($(wc -l <"$out/rows.csv") - 1))" >&2
