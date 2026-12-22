#!/bin/sh
# Regression test for rule release-second-review (version 1).
# A release note in releases/ is published only after a second seat other than its author has
# approved it in reviews/<release>.md (release, reviewer, decision: approved).
# Fails on a tree with a release note that has no second-seat approval; passes when every release
# note has one. Usage: sh scripts/review-check.sh [<release> ...]
set -eu

trim() {
  v="$1"
  while [ "${v# }" != "$v" ]; do v="${v# }"; done
  while [ "${v% }" != "$v" ]; do v="${v% }"; done
  printf '%s' "$v"
}

lower() {
  printf '%s' "$1" | tr 'A-Z' 'a-z'
}

field() {
  # field <file> <key>: the value of the first "<key>:" line in <file>
  file="$1"; key="$2"; value=""
  while IFS= read -r line; do
    case "$line" in
      "$key":*)
        if [ -z "$value" ]; then value="$(trim "${line#"$key":}")"; fi ;;
    esac
  done < "$file"
  printf '%s' "$value"
}

check_one() {
  rel="$1"
  note="releases/$rel.md"
  [ -f "$note" ] || { echo "no release note $note"; return 1; }
  author="$(field "$note" author)"
  [ -n "$author" ] || { echo "release note $note names no author"; return 1; }
  review="reviews/$rel.md"
  [ -f "$review" ] || { echo "missing second review: $review"; return 1; }
  release_in_review="$(field "$review" release)"
  reviewer="$(field "$review" reviewer)"
  decision="$(field "$review" decision)"
  [ "$release_in_review" = "$rel" ] || { echo "review $review is for release '$release_in_review', not '$rel'"; return 1; }
  [ -n "$reviewer" ] || { echo "review $review names no reviewer"; return 1; }
  [ "$(lower "$reviewer")" != "$(lower "$author")" ] || { echo "review of $rel is not by a second seat (author and reviewer are both '$author')"; return 1; }
  [ "$decision" = "approved" ] || { echo "review of $rel is not approved ($decision)"; return 1; }
  echo "reviewed $rel by $reviewer"
}

if [ "$#" -gt 0 ]; then
  for rel in "$@"; do check_one "$rel"; done
else
  found=0
  for note in releases/*.md; do
    [ -f "$note" ] || continue
    found=1
    base="$(basename "$note")"
    check_one "${base%.md}"
  done
  [ "$found" = 1 ] || { echo "no release notes to check"; exit 1; }
fi
