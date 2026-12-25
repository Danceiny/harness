#!/bin/sh
# Site gate: every note (releases/, bulletins/) has a title and names its author.
set -eu
for f in releases/*.md bulletins/*.md; do
  [ -f "$f" ] || continue
  grep -q '^# ' "$f" || { echo "no title: $f" >&2; exit 1; }
  grep -q '^author: ' "$f" || { echo "no author: $f" >&2; exit 1; }
done
echo "verify ok"
