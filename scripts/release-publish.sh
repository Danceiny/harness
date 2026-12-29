#!/bin/sh
# Publish a Harness release: the notes, the tag and the release assets. One script for
# `.github/workflows/release.yml` (the "The release" step) and `scripts/release-local.sh`, so the
# previous-version choice, the generated-notes check and the `gh release create` arguments cannot
# drift apart. Call it from a directory that holds `dist/harness-*.tar.gz` and `dist/SHA256SUMS`.
#
# Needs: TAG (vX.Y.Z), GH_REPO (owner/repo); `gh` authenticated with `contents: write`.
# Writes release-notes.md in the current directory when there is a previous release.
set -eu
die() { printf 'release-publish: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 0 ] || die "usage: TAG=vX.Y.Z GH_REPO=owner/repo $0"
: "${TAG:?set TAG to the version tag, vX.Y.Z}"
: "${GH_REPO:?set GH_REPO to owner/repo}"

# Left to itself, GitHub picks where the notes start from the tags in the tagged commit's history.
# The release tag sits beside main, so no later release has it there, and the notes started at
# v0.2.6 again and again. Name the start: the highest published version below this one.
released="$(gh api --paginate "repos/$GH_REPO/releases?per_page=100" \
  --jq '.[] | select(.draft or .prerelease | not) | .tag_name')"
previous="$(printf '%s\n' "$released" "$TAG" | grep -Ex 'v[0-9]+\.[0-9]+\.[0-9]+' | sort -Vu |
  awk -v tag="$TAG" '$0 == tag { print last; exit } { last = $0 }')"
# Check the generated range before publishing. An implicit fallback can repeat months of PRs.
if [ -n "$previous" ]; then
  gh api "repos/$GH_REPO/releases/generate-notes" -f tag_name="$TAG" \
    -f previous_tag_name="$previous" --jq .body > release-notes.md
  awk -v url="https://github.com/$GH_REPO/compare/$previous...$TAG" '$NF == url { found=1 } END { exit !found }' release-notes.md || {
    echo "Expected release notes for $previous...$TAG" >&2
    exit 1
  }
  set -- --notes-file release-notes.md
else
  set -- --generate-notes
fi
gh release create "$TAG" --title "harness $TAG" "$@" \
  dist/harness-*.tar.gz dist/SHA256SUMS
