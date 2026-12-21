#!/bin/sh
# Record which golden seats are in use while a verify runs, and how long a
# locked verify waits for the machine-wide lock.
#
# Read-only: only lists /tmp/harness-golden and probes the lock with a
# non-blocking flock; it never touches a seat, a worktree, or ~/.harness.
#
# Usage:
#   sh experiments/sell-03/scripts/watch_seats.sh <seconds> [out.log]
#
# It samples every 3 seconds until <seconds> have passed (or you stop it with
# Ctrl-C / SIGTERM) and appends one line per sample:
#   <utc> lock=free|held seats=[<name>,...] n=<count>
set -eu

DURATION="${1:-60}"
OUT="${2:-/tmp/sell-03/seatwatch.log}"
mkdir -p "$(dirname "$OUT")"
: >> "$OUT"

end=$(( $(date +%s) + DURATION ))
while [ "$(date +%s)" -lt "$end" ]; do
  ts=$(date -u +%FT%TZ)
  if python3 -c 'import fcntl,sys
l=open("/tmp/harness-golden-verify.lock","a+")
try:
    fcntl.flock(l, fcntl.LOCK_EX|fcntl.LOCK_NB); fcntl.flock(l, fcntl.LOCK_UN); sys.exit(0)
except BlockingIOError:
    sys.exit(1)' 2>/dev/null; then
    lock=free
  else
    lock=held
  fi
  seats=$(ls /tmp/harness-golden 2>/dev/null | sort | tr '\n' ',' | sed 's/,$//')
  if [ -z "$seats" ]; then
    n=0
  else
    n=$(printf '%s\n' "$seats" | awk -F, '{print NF}')
  fi
  printf '%s lock=%s seats=[%s] n=%s\n' "$ts" "$lock" "$seats" "$n" >> "$OUT"
  sleep 3
done
