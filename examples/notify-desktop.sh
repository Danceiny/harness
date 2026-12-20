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
  # The title and the body are passed in as arguments. Read out of the environment with
  # `system attribute`, some text (a title that ends in 授权访问) makes osascript fail with
  # error -1700, and the notification is lost.
  osascript -e 'on run argv' \
    -e 'display notification (item 2 of argv) with title (item 1 of argv)' \
    -e 'end run' "$title" "$body"
elif command -v notify-send >/dev/null 2>&1; then
  urgency=normal
  [ "${HARNESS_EVENT_URGENT:-false}" = "true" ] && urgency=critical
  notify-send --urgency="$urgency" "$title" "$body"
else
  printf '%s — %s\n' "$title" "$body" >&2
  exit 1
fi
