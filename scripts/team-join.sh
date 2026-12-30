#!/usr/bin/env bash
# Run in your own terminal. Never put the invitation in this script.
set +x
set -eu
export PATH="$PATH:$HOME/.local/bin"
if status=$(harness team status 2>&1); then
    printf '%s\n' "$status"
    exit 0
fi
case "$status" in
    *"this engineer is in no team:"*) ;;
    *) printf '%s\n' "$status" >&2; exit 1 ;;
esac
printf 'Check team ID, name and endpoint before approving. Paste private invite (hidden): ' >&2
IFS= read -rs invite </dev/tty
printf '\n' >&2
invite=${invite#"${invite%%[![:space:]]*}"}
invite=${invite#harness team join }
[[ $invite =~ ^harness-team:[A-Za-z0-9_-]+=*$ ]] || { echo 'Invalid invitation format.' >&2; exit 1; }
harness team join "$invite"
unset invite
harness team status
