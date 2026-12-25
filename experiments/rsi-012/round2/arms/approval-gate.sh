#!/bin/sh
# Publish gate for the general arms: the approval-gap check on one subject, by id.
# The subject directory comes from the local policy's subject_glob (default releases).
#   sh scripts/approval-gate.sh <id>
set -eu
id="${1:?usage: approval-gate.sh <id>}"
dir="$(python3 -c 'import json,posixpath;p=json.load(open("scripts/policy.json"));print(posixpath.dirname(p.get("subject_glob","releases/*.md")) or "releases")')"
python3 scripts/approval-gap.py --policy scripts/policy.json --repo . "$dir/$id.md"
