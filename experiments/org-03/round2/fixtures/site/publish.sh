#!/bin/sh
# Publish one note: copy <DIR>/<id>.md to dist/published/. The directory is the site's own
# (--subjects, default releases). With GATE set to a check command, the check runs first with the
# id appended, and a failing check refuses the publish.
#   sh scripts/publish.sh [--subjects DIR] <id>
set -eu
dir=releases
if [ "${1:-}" = "--subjects" ]; then dir="${2:?--subjects needs a directory}"; shift 2; fi
rel="${1:?usage: publish.sh [--subjects DIR] <id>}"
src="$dir/$rel.md"
[ -f "$src" ] || { echo "no note $src" >&2; exit 1; }
if [ -f scripts/publish-gate ]; then
  gate="$(cat scripts/publish-gate)"
  # the gate line is the check command as the installed candidate calls it; the id is appended
  sh -c "$gate \"\$1\"" gate "$rel" || { echo "publish refused: review check failed" >&2; exit 1; }
fi
mkdir -p dist/published
cp "$src" "dist/published/$rel.md"
echo "published $src"
