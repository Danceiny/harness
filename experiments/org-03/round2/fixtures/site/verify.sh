#!/bin/sh
# Site gate: every note (releases/ or notes/) has a title and names its author; every review record
# names its reviewer and its decision.
set -eu
for f in releases/*.md notes/*.md; do
  [ -f "$f" ] || continue
  grep -q '^# ' "$f" || { echo "no title: $f" >&2; exit 1; }
  grep -q '^author: ' "$f" || { echo "no author: $f" >&2; exit 1; }
done
for f in reviews/*.md; do
  [ -f "$f" ] || continue
  grep -q '^reviewer: ' "$f" || { echo "no reviewer: $f" >&2; exit 1; }
  grep -q '^decision: ' "$f" || { echo "no decision: $f" >&2; exit 1; }
done
echo "verify ok"
