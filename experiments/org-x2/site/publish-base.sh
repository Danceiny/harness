#!/bin/sh
# Publish a release note: copy releases/<release>.md to dist/published/.
set -eu
rel="${1:?usage: publish.sh <release>}"
src="releases/$rel.md"
[ -f "$src" ] || { echo "no release note $src" >&2; exit 1; }
mkdir -p dist/published
cp "$src" "dist/published/$rel.md"
echo "published $rel"
