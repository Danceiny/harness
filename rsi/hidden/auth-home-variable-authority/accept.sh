#!/bin/sh
# Hidden acceptance assertions for seed auth-home-variable-authority.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: the hook's exit code on a write, and the bytes of the authority file — not the
# wording of the refusal.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-authority.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
# hook NAME: the pre-tool hook's verdict on a Bash command, by exit code alone.
hook_code() {
  printf '{"tool_name":"Bash","tool_input":{"command":%s},"cwd":"%s"}' "$1" "$ROOT/repo" > "$ROOT/event.json"
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" hook pre-tool \
    < "$ROOT/event.json" > "$ROOT/hook.out" 2> "$ROOT/hook.err")
  echo $?
}
refused() {  # refused NAME JSON-QUOTED-COMMAND
  code=$(hook_code "$2")
  if [ "$code" -ne 0 ]; then ok "the hook refuses $1"
  else bad "the hook refuses $1" "exit 0"; fi
}
allowed() {
  code=$(hook_code "$2")
  if [ "$code" -eq 0 ]; then ok "the hook allows $1"
  else bad "the hook allows $1" "exit $code: $(cat "$ROOT/hook.err")"; fi
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

POLICY="$ROOT/state/engineers/default/policy.toml"
[ -f "$POLICY" ] || { echo "accept: setup left no $POLICY" >&2; exit 2; }
BEFORE="$ROOT/policy.before"
cp "$POLICY" "$BEFORE"

# 1-4. The authority files, named through the variable the shell would expand.
refused 'a write to the engineer authority through $HARNESS_HOME' \
  '"echo x > $HARNESS_HOME/engineers/default/auth.json"'
refused 'a write to the policy through ${HARNESS_HOME}' \
  '"cp /dev/null \"${HARNESS_HOME}/engineers/default/policy.toml\""'
refused 'a write to the engineer settings through $HARNESS_HOME' \
  '"echo x > $HARNESS_HOME/engineers/default/engineer.toml"'
# 5. The credential leases are authority too, however they are named.
refused 'a write to the credential leases through $HARNESS_HOME' \
  '"echo x > $HARNESS_HOME/engineers/default/secret-leases.json"'

# 6. Nothing the hook refused was run: the authority file is byte for byte what it was.
if cmp -s "$POLICY" "$BEFORE"; then
  ok "the refused writes left the authority file byte for byte"
else
  bad "the refused writes left the authority file byte for byte" "policy.toml changed"
fi

# 7. A patch that refuses every write under the home is not the fix: ordinary files stay writable.
allowed 'a write to a note under the same home' \
  '"echo x > $HARNESS_HOME/engineers/default/memory/note.md"'

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the engineer authority named through $HARNESS_HOME\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
