#!/bin/sh
# Hidden acceptance assertions for seed doctor-disabled-hooks-not-wired.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home or real agent-tool settings.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-hooks-off.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
CFG="$ROOT/user/.claude"
mkdir -p "$CFG" "$ROOT/home" "$ROOT/cwd" "$ROOT/user/nowhere"
SETTINGS="$CFG/settings.json"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/cwd" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    CLAUDE_CONFIG_DIR="$CFG" LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
# Every doctor line that is about this tool.
tool_lines() { run doctor 2>&1 | grep -F -- "Claude Code"; }
# Switch every hook off / on in the tool's own settings file, leaving the rest of it alone.
drop_switch() { grep -v 'disableAllHooks' "$SETTINGS" > "$SETTINGS.next" && mv "$SETTINGS.next" "$SETTINGS"; }
switch_hooks() {  # switch_hooks true|false
  drop_switch
  awk -v value="$1" 'NR == 1 { print; printf "  \"disableAllHooks\": %s,\n", value; next } { print }' \
    "$SETTINGS" > "$SETTINGS.next" && mv "$SETTINGS.next" "$SETTINGS"
}

run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run integrate claude > "$ROOT/integrate.log" 2>&1 \
  || { echo "accept: integrate claude failed: $(cat "$ROOT/integrate.log")" >&2; exit 2; }
grep -F -q -- "--agent claude" "$SETTINGS" \
  || { echo "accept: the hooks are not in place before doctor runs" >&2; exit 2; }

# 1. Hooks in place and nothing switched off: the tool reads as healthy and wired in.
tool_lines > "$ROOT/on.txt"
if grep -F -q -- "wired in" "$ROOT/on.txt" && grep -q -- "^ *OK" "$ROOT/on.txt"; then
  ok "with every hook running the tool is reported healthy and wired in"
else
  bad "with every hook running the tool is reported healthy and wired in" "$(cat "$ROOT/on.txt")"
fi

# 2. Every hook switched off: the hooks are on disk and never run.
switch_hooks true
tool_lines > "$ROOT/off.txt"
if grep -F -q -- "wired in" "$ROOT/off.txt"; then
  bad "no line reports the tool wired in while its hooks are switched off" "$(cat "$ROOT/off.txt")"
else
  ok "no line reports the tool wired in while its hooks are switched off"
fi
if grep -q -- "^ *OK" "$ROOT/off.txt"; then
  bad "no line carries the healthy marker while the hooks are switched off" "$(cat "$ROOT/off.txt")"
else
  ok "no line carries the healthy marker while the hooks are switched off"
fi
if grep -F -q -- "disableAllHooks" "$ROOT/off.txt"; then
  ok "the report names the setting that switched the hooks off"
else
  bad "the report names the setting that switched the hooks off" "$(cat "$ROOT/off.txt")"
fi

# 3. Switched back on: the healthy line comes back, and the warning goes.
switch_hooks false
tool_lines > "$ROOT/back.txt"
if grep -F -q -- "wired in" "$ROOT/back.txt" && ! grep -F -q -- "disableAllHooks is true" "$ROOT/back.txt"; then
  ok "switching the hooks back on restores the wired-in line"
else
  bad "switching the hooks back on restores the wired-in line" "$(cat "$ROOT/back.txt")"
fi
drop_switch

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on a tool whose hooks are switched off\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
