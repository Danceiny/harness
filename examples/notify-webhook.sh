#!/bin/sh
# A harness notify channel: post the event to a webhook that accepts {"text": "..."}.
#   [notify]
#   command = "HARNESS_WEBHOOK_URL=https://chat.example.com/hooks/XXXX /path/to/notify-webhook.sh"
# Keep the URL out of files you commit: it is a credential.
set -eu
: "${HARNESS_WEBHOOK_URL:?set HARNESS_WEBHOOK_URL}"
cat >/dev/null

mark=""
[ "${HARNESS_EVENT_URGENT:-false}" = "true" ] && mark="[needs you] "
text="${mark}${HARNESS_EVENT_TITLE:-harness event} (${HARNESS_EVENT_ENGINEER_NAME:-engineer}, ${HARNESS_EVENT_PROJECT:-no project})
${HARNESS_EVENT_BODY:-}"

# Build the JSON with python so quotes and newlines in the text are escaped correctly.
payload=$(HARNESS_TEXT="$text" python3 -c 'import json, os; print(json.dumps({"text": os.environ["HARNESS_TEXT"]}))')
curl -fsS -m 10 -X POST -H "Content-Type: application/json" --data-binary "$payload" "$HARNESS_WEBHOOK_URL" >/dev/null
