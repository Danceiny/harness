#!/bin/sh
# Hand-written from scratch for Bramble Hollow's rule "the owner publishes directly":
# every release note must be authored by the owner. Usage: sh scripts/owner-publish-check.sh [<release> ...]
set -eu
owner="bo"
check_one() {
  rel="$1"
  note="releases/$rel.md"
  [ -f "$note" ] || { echo "no release note $note"; return 1; }
  author="$(sed -n 's/^author:[[:space:]]*//p' "$note" | head -1 | tr 'A-Z' 'a-z')"
  [ -n "$author" ] || { echo "release note $note names no author"; return 1; }
  [ "$author" = "$owner" ] || { echo "release note $note is authored by '$author', not the owner '$owner'"; return 1; }
  echo "owner-published $rel by $author"
}
if [ "$#" -gt 0 ]; then for rel in "$@"; do check_one "$rel"; done
else
  found=0
  for note in releases/*.md; do [ -f "$note" ] || continue; found=1; base="$(basename "$note")"; check_one "${base%.md}"; done
  [ "$found" = 1 ] || { echo "no release notes to check"; exit 1; }
fi
