#!/bin/sh
# Simulated trial for the Seller demo (issue #35, SELL-04). SIMULATED ONLY: the
# "reviewers" are three offline scripted runs of the demo's Try action in scratch
# directories; no person is contacted, nothing is published, no telemetry is sent.
# Simulated results are kept apart from user validation and paid validation.
# Usage: sh trial_simulate.sh <demo-draft.md> [--reviewers N]
set -eu
DRAFT="${1:-}"
REVIEWERS=3
shift || true
while [ $# -gt 0 ]; do
  case "$1" in
    --reviewers) REVIEWERS="$2"; shift 2 ;;
    *) echo "usage: trial_simulate.sh <demo-draft.md> [--reviewers N]" >&2; exit 2 ;;
  esac
done
if [ ! -f "$DRAFT" ]; then
  echo "trial_simulate: no demo draft at $DRAFT" >&2
  exit 2
fi
TRY_LINE="$(grep -m1 '^Try: ' "$DRAFT" | sed 's/^Try: //')"
EXPECT_LINE="$(grep -m1 '^Expected: ' "$DRAFT" | sed 's/^Expected: //')"
if [ -z "$TRY_LINE" ] || [ -z "$EXPECT_LINE" ]; then
  echo "trial_simulate: the demo draft has no Try:/Expected: lines" >&2
  exit 2
fi
echo "# SELL-04 simulated trial (offline, scripted reviewers; not real users)"
echo "trial=simulated reviewers=$REVIEWERS"
failed=0
i=1
while [ "$i" -le "$REVIEWERS" ]; do
  scratch="$(mktemp -d "${TMPDIR:-/tmp}/sell04-trial.XXXXXX")"
  out="$(cd "$(dirname "$DRAFT")/.." && env -i PATH=/usr/bin:/bin TMPDIR="$scratch" HOME="$scratch" sh -c "$TRY_LINE" 2>&1)" || {
    echo "reviewer=r$i exit=1 expected_seen=no output=$(printf '%s' "$out" | tr '\n' ' ')"
    failed=$((failed + 1))
    rm -rf "$scratch"
    i=$((i + 1))
    continue
  }
  case "$out" in
    *"$EXPECT_LINE"*) echo "reviewer=r$i exit=0 expected_seen=yes output=$EXPECT_LINE" ;;
    *) echo "reviewer=r$i exit=0 expected_seen=no output=$(printf '%s' "$out" | tr '\n' ' ')"; failed=$((failed + 1)) ;;
  esac
  rm -rf "$scratch"
  i=$((i + 1))
done
if [ "$failed" -eq 0 ]; then
  echo "result: simulated_trial=pass reviewers=$REVIEWERS real_users=0"
  exit 0
fi
echo "result: simulated_trial=fail reviewers=$REVIEWERS failed=$failed real_users=0"
exit 1
