#!/bin/sh
# Hidden acceptance assertions for seed doctor-broken-cli-not-wired.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home or real agent-tool settings.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-broken-cli.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user/.codebuddy/bin" "$ROOT/home" "$ROOT/cwd" "$ROOT/user/nowhere"
# The tool is found by its directory; the program the directory points at is gone.
ln -s "$ROOT/user/missing-app" "$ROOT/user/.codebuddy/bin/buddycn" || exit 2
SETTINGS="$ROOT/user/.codebuddy/settings.json"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/cwd" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
tool_lines() { run doctor 2>&1 | grep -F -- "CodeBuddy"; }
check() {  # check <when> <file>
  when="$1"; file="$2"
  if grep -F -q -- "cannot start" "$file"; then
    ok "$when: the tool is reported as unable to start"
  else
    bad "$when: the tool is reported as unable to start" "$(cat "$file")"
  fi
  if grep -F -q -- "wired in" "$file"; then
    bad "$when: no line claims the tool is wired in" "$(cat "$file")"
  else
    ok "$when: no line claims the tool is wired in"
  fi
  if grep -q -- "^ *OK" "$file"; then
    bad "$when: no line carries the healthy marker" "$(cat "$file")"
  else
    ok "$when: no line carries the healthy marker"
  fi
}

run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

tool_lines > "$ROOT/before.txt"
check "before the hooks are written" "$ROOT/before.txt"

run integrate codebuddy > "$ROOT/integrate.log" 2>&1
if grep -F -q -- "--agent codebuddy" "$SETTINGS" 2> /dev/null; then
  ok "the hooks are written all the same"
else
  bad "the hooks are written all the same" "$(cat "$ROOT/integrate.log")"
  echo "accept: the hooks were not written, so the report cannot be judged" >&2
  exit 2
fi

tool_lines > "$ROOT/after.txt"
check "after the hooks are written" "$ROOT/after.txt"

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on a tool whose CLI cannot start\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
