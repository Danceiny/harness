#!/bin/sh
# Check a Seller demo draft (issue #35, SELL-04): it must say how to start, what the
# expected output is, how a failure is handled and how to roll back, must name the
# evidence id it cites, and must carry the simulated-demo marker.
# Usage: sh check_demo_draft.sh <demo-draft.md>
set -eu
DRAFT="${1:-}"
if [ -z "$DRAFT" ] || [ ! -f "$DRAFT" ]; then
  echo "check_demo_draft: usage: check_demo_draft.sh <demo-draft.md>" >&2
  exit 2
fi
missing=""
for section in "## Start" "## Expected output" "## Failure handling" "## Rollback"; do
  grep -F -q "$section" "$DRAFT" || missing="$missing $section"
done
grep -F -q "Try: " "$DRAFT" || missing="$missing Try:"
grep -F -q "Expected: " "$DRAFT" || missing="$missing Expected:"
grep -F -q "SIMULATED DEMO" "$DRAFT" || missing="$missing SIMULATED-DEMO"
grep -E -q 'E-[0-9]{8}-[0-9a-f]{6}' "$DRAFT" || missing="$missing evidence-id"
if [ -n "$missing" ]; then
  echo "demo_draft=invalid missing:$missing"
  exit 1
fi
echo "demo_draft=valid sections=4 evidence_cited=yes simulated_marker=yes"
