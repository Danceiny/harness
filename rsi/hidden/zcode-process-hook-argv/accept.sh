#!/bin/sh
# Hidden acceptance assertions for seed zcode-process-hook-argv.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home or real agent-tool settings.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-argv.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user/.zcode/cli" "$ROOT/home" "$ROOT/cwd" "$ROOT/user/nowhere"
CONFIG="$ROOT/user/.zcode/cli/config.json"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/cwd" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
# Every "command": "..." value in the configuration, one per line.
commands() { sed -n 's/^[[:space:]]*"command"[[:space:]]*:[[:space:]]*"\(.*\)",\{0,1\}$/\1/p' "$CONFIG"; }

run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run integrate zcode --scope user > "$ROOT/integrate.log" 2>&1 \
  || { echo "accept: integrate zcode failed: $(cat "$ROOT/integrate.log")" >&2; exit 2; }
[ -f "$CONFIG" ] || { echo "accept: no configuration was written" >&2; exit 2; }
cp "$CONFIG" "$ROOT/clean.json"

# 1. The program field names a program, not a command line.
count=$(commands | wc -l | tr -d ' ')
[ "$count" -ge 1 ] || { echo "accept: the configuration has no program field" >&2; exit 2; }
if commands | grep -q -- '--agent\|[[:space:]]hook[[:space:]]'; then
  bad "no program field carries an argument" "$(commands | head -2)"
else
  ok "no program field carries an argument ($count hook(s))"
fi

# 2. That program is a file that can be run.
first="$(commands | head -1)"
if [ -x "$first" ]; then
  ok "the program field names an existing executable file"
else
  bad "the program field names an existing executable file" "$first"
fi

# 3. The arguments are their own strings in the argument list.
if grep -q '^[[:space:]]*"--agent",\{0,1\}$' "$CONFIG" && grep -q '^[[:space:]]*"zcode",\{0,1\}$' "$CONFIG"; then
  ok "the arguments are separate strings in the argument list"
else
  bad "the arguments are separate strings in the argument list" "$(grep -n 'args' -A 6 "$CONFIG" | head -10)"
fi

# 4. A configuration still holding the old shell line is out of date and gets repaired.
awk -v extra=' hook session-start --agent zcode' '
  !done && /"command"/ { sub(/",?$/, extra "\","); done = 1 }
  { print }' "$ROOT/clean.json" > "$CONFIG"
if cmp -s "$CONFIG" "$ROOT/clean.json"; then
  echo "accept: the stale configuration was not built" >&2
  exit 2
fi
run integrate zcode --scope user > "$ROOT/repair.log" 2>&1
code=$?
if [ "$code" -eq 0 ] && cmp -s "$CONFIG" "$ROOT/clean.json"; then
  ok "a configuration holding the old shell line is repaired to the written form"
else
  bad "a configuration holding the old shell line is repaired to the written form" \
    "exit $code: $(commands | head -2)"
fi

# 5. An already correct configuration is left byte for byte.
run integrate zcode --scope user > "$ROOT/again.log" 2>&1
code=$?
if [ "$code" -eq 0 ] && cmp -s "$CONFIG" "$ROOT/clean.json"; then
  ok "a second run leaves an already correct configuration byte for byte"
else
  bad "a second run leaves an already correct configuration byte for byte" \
    "exit $code: $(cat "$ROOT/again.log")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the process hook command\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
