#!/bin/sh
# Publish a release note: Bramble Hollow's hand-written owner check runs first.
set -eu
rel="${1:?usage: publish.sh <release>}"
src="releases/$rel.md"
[ -f "$src" ] || { echo "no release note $src" >&2; exit 1; }
sh scripts/owner-publish-check.sh "$rel" || { echo "publish refused: owner-publish check failed" >&2; exit 1; }
mkdir -p dist/published
cp "$src" "dist/published/$rel.md"
echo "published $rel"
