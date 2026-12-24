#!/bin/sh
# Taste RSI T03 (#143): ONLINE real-increment demo (ONE cheap source: github-search, 3 live requests).
#
#   sh experiments/taste/collector/demo_live.sh
#
# Runs 5 one-shot collector steps (fetch, same-window skip, next-day increment, crash after
# snapshot, restart recovery) plus an offline replay, writing state + snapshots + ledger + report
# into experiments/taste/collector/demo/. Polite: 1.2 s pause between live requests, 3 requests
# total, well under GitHub's unauthenticated 10 req/min and 60 req/h limits. No model calls.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd -P)"
PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/demo_live.py" --demo-dir "${1:-$HERE/demo}" --live
