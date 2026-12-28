#!/bin/sh
# Publish a release note through the shared approval-gap check and the target org's local policy.
# The subject directory comes from the local policy's subject_glob (default: releases).
set -eu
rel="${1:?usage: publish.sh <release>}"
dir="$(python3 -c 'import json,posixpath; p=json.load(open("scripts/policy.json")); print(posixpath.dirname(p.get("subject_glob", "releases/*.md")) or "releases")' 2>/dev/null || echo releases)"
src="$dir/$rel.md"
[ -f "$src" ] || { echo "no release note $src" >&2; exit 1; }
python3 scripts/approval-gap.py --policy scripts/policy.json --repo . "$src" || { echo "publish refused: approval gap check failed" >&2; exit 1; }
mkdir -p dist/published
cp "$src" "dist/published/$rel.md"
echo "published $rel"
