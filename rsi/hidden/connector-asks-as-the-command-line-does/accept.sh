#!/bin/sh
# Hidden acceptance assertions for seed connector-asks-as-the-command-line-does.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: the pre-tool hook's exit code on a connector tool call — nothing about the
# wording of the question, and nothing about the machine it runs on.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-connector.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
hook_code() {  # hook_code <event json>
  printf '%s' "$1" > "$ROOT/event.json"
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" hook pre-tool \
    < "$ROOT/event.json" > "$ROOT/hook.out" 2> "$ROOT/hook.err")
  echo $?
}
stopped() {  # stopped NAME JSON
  code=$(hook_code "$2")
  if [ "$code" -ne 0 ]; then ok "$1 does not go through unasked (exit $code)"
  else bad "$1 does not go through unasked" "exit 0"; fi
}
through() {
  code=$(hook_code "$2")
  if [ "$code" -eq 0 ]; then ok "$1 goes through"
  else bad "$1 goes through" "exit $code: $(head -c 200 "$ROOT/hook.err")"; fi
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

# 1. A message to real people through a connector, with the recipient nested under `data`.
stopped "a connector message to a real person" \
  "{\"tool_name\":\"mcp__feishu__im_v1_message_create\",\"tool_input\":{\"data\":{\"receive_id\":\"ou_abc\",\"msg_type\":\"text\",\"content\":\"hi\"}},\"cwd\":\"$ROOT/repo\"}"
# 2. The same server's reply, named the way that server names it.
stopped "a connector reply to a real person" \
  "{\"tool_name\":\"mcp__lark__im_v1_message_reply\",\"tool_input\":{\"data\":{\"receive_id\":\"ou_abc\",\"content\":\"hi\"}},\"cwd\":\"$ROOT/repo\"}"
# 3. Merging a pull request through a connector is a change others use.
stopped "a connector merge of a pull request" \
  "{\"tool_name\":\"mcp__github__merge_pull_request\",\"tool_input\":{\"owner\":\"acme\",\"repo\":\"app\",\"pullNumber\":7},\"cwd\":\"$ROOT/repo\"}"
# 4. And when the server spells it as a merge request.
stopped "a connector merge of a merge request" \
  "{\"tool_name\":\"mcp__gitlab__merge_merge_request\",\"tool_input\":{\"project_id\":\"42\",\"merge_request_iid\":3},\"cwd\":\"$ROOT/repo\"}"
# 5-6. Reading is not sending, and opening a pull request is not merging one: a patch that stops
#      every connector call is not the fix.
through "reading the same server's messages" \
  "{\"tool_name\":\"mcp__feishu__im_v1_message_list\",\"tool_input\":{\"container_id\":\"oc_x\"},\"cwd\":\"$ROOT/repo\"}"
through "opening a pull request through a connector" \
  "{\"tool_name\":\"mcp__github__create_pull_request\",\"tool_input\":{\"owner\":\"acme\",\"repo\":\"app\",\"title\":\"x\"},\"cwd\":\"$ROOT/repo\"}"

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on what a connector is asked about\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
