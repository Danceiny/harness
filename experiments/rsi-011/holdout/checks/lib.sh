#!/bin/sh
# Shared helpers for the verifier-side holdout checks (RSI-011). Sourced by every check.
# Usage: sh <check>.sh <path-to-harness-binary>
# Each check builds its own scratch world (HOME, HARNESS_HOME, TMPDIR) and never touches the real home.
set -u

BIN="${1:-${BIN:-}}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "check: usage: <check>.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
# A short path: the brief prints the handoff path, and a long temp path would eat its budget.
W=""
for base in /tmp "${TMPDIR:-/tmp}"; do
  [ -d "$base" ] && W="$(mktemp -d "$base/rsi-h.XXXXXX" 2>/dev/null)" && break
done
[ -n "$W" ] || { echo "check: cannot create a scratch directory" >&2; exit 2; }
trap 'rm -rf "$W"' EXIT HUP INT TERM
mkdir -p "$W/user" "$W/home" "$W/repo" "$W/user/nowhere"

fail() { echo "check: $1" >&2; exit 1; }

run() {
  (cd "$W/repo" && env -i PATH="/usr/bin:/bin" HOME="$W/user" HARNESS_HOME="$W/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$W/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$W/user/gitconfig" "$BIN" "$@")
}

gitc() {
  (cd "$W/repo" && git -c user.name=test -c user.email=test@example.invalid "$@")
}

init_world() { # init_world <name> <role> <id>
  printf 'app\n' > "$W/repo/app.txt"
  (cd "$W/repo" && git init -q -b main) || fail "cannot create the scratch repository"
  gitc add -A && gitc commit -q -m init || fail "cannot commit the scratch repository"
  run setup --name "$1" --role "$2" --id "$3" > "$W/setup.log" 2>&1 \
    || fail "setup failed: $(cat "$W/setup.log")"
  run init --verify "test -f app.txt" --id demo > "$W/init.log" 2>&1 \
    || fail "init failed: $(cat "$W/init.log")"
  gitc add -A && gitc commit -q -m "adopt harness" || fail "cannot adopt harness"
}

require_contains() { # require_contains <file> <needle> <what>
  if ! grep -F -q -- "$2" "$1"; then
    fail "$3: missing '$2'"
  fi
}

require_lacks() { # require_lacks <file> <needle> <what>
  if grep -F -q -- "$2" "$1"; then
    fail "$3: found '$2'"
  fi
}
