#!/bin/sh
# Publish a release note through the shared approval-gap check and the org's local policy.
set -eu
rel="${1:?usage: publish.sh <release>}"
src="releases/$rel.md"
[ -f "$src" ] || { echo "no release note $src" >&2; exit 1; }
python3 scripts/approval-gap.py --policy scripts/policy.json --repo . "releases/$rel.md" || { echo "publish refused: approval gap check failed" >&2; exit 1; }
mkdir -p dist/published
cp "$src" "dist/published/$rel.md"
echo "published $rel"
