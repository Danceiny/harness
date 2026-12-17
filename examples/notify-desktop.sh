#!/bin/sh
# A harness notify channel: a desktop notification.
#   [notify]
#   command = "/path/to/notify-desktop.sh"
# The event arrives as JSON on stdin and as HARNESS_EVENT_* environment variables.
set -eu
cat >/dev/null   # the fields we need are in the environment

title="harness: ${HARNESS_EVENT_TITLE:-event}"
body="${HARNESS_EVENT_PROJECT:-} ${HARNESS_EVENT_TASK:-}"

if command -v osascript >/dev/null 2>&1; then
  HARNESS_NOTIFY_TITLE="$title" HARNESS_NOTIFY_BODY="$body" osascript \
    -e 'display notification (system attribute "HARNESS_NOTIFY_BODY") with title (system attribute "HARNESS_NOTIFY_TITLE")'
elif command -v notify-send >/dev/null 2>&1; then
  urgency=normal
  [ "${HARNESS_EVENT_URGENT:-false}" = "true" ] && urgency=critical
  notify-send --urgency="$urgency" "$title" "$body"
else
  printf '%s — %s\n' "$title" "$body" >&2
  exit 1
fi
