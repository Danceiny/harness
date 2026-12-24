#!/bin/sh
# Record which golden seats are in use while a verify runs, and whether the
# machine-wide lock is held.
#
# Seats: before d5cb9de (released in 0.2.1) every replay used the fixed
# /tmp/harness-golden/<case>; since then each replay seats its cases under a
# process-private root, ${TMPDIR:-/tmp}/harness-golden-<pid>-<seq>/<case>
# (rust/tests/support/mod.rs). Both are listed: an old seat as <case>, a current
# one as harness-golden-<pid>-<seq>/<case>. Template roots
# (harness-golden-template-*) and the lock file are not seats and are left out.
#
# Read-only: it lists those directories and probes the lock with a non-blocking
# flock that it drops at once. It never creates the lock file (a missing one is
# reported as lock=absent) and never touches a seat, a worktree or ~/.harness;
# the only file it writes is the log you name.
#
# Usage:
#   sh experiments/sell-03/scripts/watch_seats.sh <seconds> [out.log]
#
# It samples every 3 seconds until <seconds> have passed (or you stop it with
# Ctrl-C / SIGTERM) and appends one line per sample:
#   <utc> lock=free|held|absent|unknown seats=[<name>,...] n=<count>
set -eu

DURATION="${1:-60}"
OUT="${2:-/tmp/sell-03/seatwatch.log}"
LOCK=/tmp/harness-golden-verify.lock
OLD_SEATS=/tmp/harness-golden
TMP_BASE="${TMPDIR:-/tmp}"
TMP_BASE="${TMP_BASE%/}"
mkdir -p "$(dirname "$OUT")"
: >> "$OUT"

list_seats() {
  if [ -d "$OLD_SEATS" ]; then
    ls "$OLD_SEATS" 2>/dev/null || true
  fi
  for root in "$TMP_BASE"/harness-golden-*; do
    [ -d "$root" ] || continue
    name=${root##*/}
    rest=${name#harness-golden-}
    case "$rest" in *-*) ;; *) continue ;; esac
    pid=${rest%%-*}
    seq=${rest#*-}
    case "$pid" in ''|*[!0-9]*) continue ;; esac
    case "$seq" in ''|*[!0-9]*) continue ;; esac
    for seat in "$root"/*; do
      if [ -d "$seat" ]; then printf '%s/%s\n' "$name" "${seat##*/}"; fi
    done
  done
}

probe_lock() {
  [ -e "$LOCK" ] || { echo absent; return; }
  rc=0
  python3 -c 'import fcntl,sys
try:
    l=open(sys.argv[1],"r")
except OSError:
    sys.exit(3)
try:
    fcntl.flock(l, fcntl.LOCK_EX|fcntl.LOCK_NB); fcntl.flock(l, fcntl.LOCK_UN); sys.exit(0)
except BlockingIOError:
    sys.exit(1)' "$LOCK" 2>/dev/null || rc=$?
  case "$rc" in 0) echo free ;; 1) echo held ;; *) echo unknown ;; esac
}

end=$(( $(date +%s) + DURATION ))
while [ "$(date +%s)" -lt "$end" ]; do
  ts=$(date -u +%FT%TZ)
  lock=$(probe_lock)
  seats=$(list_seats | sort | tr '\n' ',' | sed 's/,$//')
  if [ -z "$seats" ]; then
    n=0
  else
    n=$(printf '%s\n' "$seats" | awk -F, '{print NF}')
  fi
  printf '%s lock=%s seats=[%s] n=%s\n' "$ts" "$lock" "$seats" "$n" >> "$OUT"
  sleep 3
done
