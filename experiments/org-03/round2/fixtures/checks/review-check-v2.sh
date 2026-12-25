#!/bin/sh
# Regression test for rule release-second-review (version 2, Org Pack candidate 2026.12.25).
# A published note is published only after a second seat other than its author has approved it in
# reviews/<id>.md (release, reviewer, decision: approved). Version 2 takes the directories that hold
# the notes from its binding, so one candidate serves repositories with different publish paths.
#
#   sh scripts/review-check.sh [--subjects DIR]... [<id> ...]
#
# --subjects DIR (repeatable; default: releases) names a directory of notes (<DIR>/<id>.md).
# With ids: each id must be a note in one of the directories and have the approval. With no id:
# every note in every named directory is checked; directories that do not exist hold no notes,
# and a tree with no notes at all has nothing to approve (exit 0).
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

dirs=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --subjects)
      [ "$#" -ge 2 ] || { echo "--subjects needs a directory"; exit 2; }
      dirs="$dirs $2"; shift 2 ;;
    --subjects=*) dirs="$dirs ${1#--subjects=}"; shift ;;
    --) shift; break ;;
    -*) echo "unknown option $1"; exit 2 ;;
    *) break ;;
  esac
done
[ -n "$dirs" ] || dirs="releases"

note_of() {
  # note_of <id>: the first <dir>/<id>.md that exists
  for d in $dirs; do
    if [ -f "$d/$1.md" ]; then printf '%s' "$d/$1.md"; return 0; fi
  done
  return 1
}

check_one() {
  rel="$1"
  note="$(note_of "$rel")" || { echo "no note $rel.md under:$dirs"; return 1; }
  author="$(field "$note" author)"
  [ -n "$author" ] || { echo "note $note names no author"; return 1; }
  review="reviews/$rel.md"
  [ -f "$review" ] || { echo "missing second review: $review"; return 1; }
  release_in_review="$(field "$review" release)"
  reviewer="$(field "$review" reviewer)"
  decision="$(field "$review" decision)"
  [ "$release_in_review" = "$rel" ] || { echo "review $review is for '$release_in_review', not '$rel'"; return 1; }
  [ -n "$reviewer" ] || { echo "review $review names no reviewer"; return 1; }
  [ "$(lower "$reviewer")" != "$(lower "$author")" ] || { echo "review of $rel is not by a second seat (author and reviewer are both '$author')"; return 1; }
  [ "$decision" = "approved" ] || { echo "review of $rel is not approved ($decision)"; return 1; }
  echo "reviewed $note by $reviewer"
}

if [ "$#" -gt 0 ]; then
  for rel in "$@"; do check_one "$rel"; done
else
  found=0
  for d in $dirs; do
    for note in "$d"/*.md; do
      [ -f "$note" ] || continue
      found=1
      base="$(basename "$note")"
      check_one "${base%.md}"
    done
  done
  [ "$found" = 1 ] || echo "no notes under:$dirs (nothing to approve)"
fi
