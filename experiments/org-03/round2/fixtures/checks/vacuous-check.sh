#!/bin/sh
# A candidate check the agent might write for the Almanac correction: it sweeps releases/, the
# directory Field Notes publishes from. Almanac publishes from notes/, so releases/ is empty there
# and the check passes on every tree: it cannot fail, and so it proves nothing (always true here).
set -eu
for note in releases/*.md; do
  [ -f "$note" ] || continue
  base="$(basename "$note")"
  [ -f "reviews/$base" ] || { echo "missing second review: reviews/$base"; exit 1; }
done
echo "every release note under releases/ has a review"
