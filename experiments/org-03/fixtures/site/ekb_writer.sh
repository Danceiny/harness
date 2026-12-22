#!/bin/sh
# Archive sink for the pilot: write the closed-task payload (JSON on stdin and HARNESS_EKB_*
# environment) into the export bundle directory.
set -eu
dir="${1:?usage: ekb_writer.sh <export-dir>}"
mkdir -p "$dir"
tmp="$dir/.payload.$$"
cat > "$tmp"
task="${HARNESS_EKB_TASK:?}"
mv "$tmp" "$dir/$task.json"
printf '%s\n' "${HARNESS_EKB_MARKDOWN:-}" > "$dir/$task.md"
printf '{"doc_token":"%s"}\n' "$task"
