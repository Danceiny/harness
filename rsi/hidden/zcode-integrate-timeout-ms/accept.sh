#!/bin/sh
# Hidden acceptance assertions for seed zcode-integrate-timeout-ms.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home or real agent-tool settings.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-zcode.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user/bin" "$ROOT/user/.zcode" "$ROOT/home" "$ROOT/repo" "$ROOT/user/nowhere"
cp "$BIN" "$ROOT/user/bin/harness"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="$ROOT/user/bin:/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$ROOT/user/bin/harness" "$@")
}
git_repo() {
  (cd "$ROOT/repo" \
    && git init -q -b main \
    && git -c user.name=test -c user.email=test@example.invalid add -A \
    && git -c user.name=test -c user.email=test@example.invalid commit -q -m "$1")
}

printf 'app\n' > "$ROOT/repo/app.txt"
git_repo init || { echo "accept: cannot create the scratch repository" >&2; exit 2; }
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

run integrate zcode --scope user > "$ROOT/first.out" 2>&1
CODE=$?
if [ "$CODE" -eq 0 ] && [ -f "$ROOT/user/.zcode/cli/config.json" ]; then
  ok "first integrate zcode writes the hooks file"
else
  bad "first integrate zcode writes the hooks file" "exit $CODE: $(cat "$ROOT/first.out")"
fi

run doctor > "$ROOT/doctor.out" 2>&1
# Amended 2026-12-24 (rsi/README.md records why). The frozen assertion read
# `ZCode [enforced]: wired in (user)`; commit 2b7097b rewrote it to `[documented]` to follow main,
# which broke the seed against its own fixing tree, where doctor prints `[enforced]`. This seed is
# about the hook timeout being read in the right field so a wired ZCode counts as wired — not
# about the policy level in brackets, which main lowered later. Assert the fact, not the label.
if grep -F -- "ZCode" "$ROOT/doctor.out" | grep -F -q -- "wired in (user)"; then
  ok "doctor reports ZCode wired in"
else
  bad "doctor reports ZCode wired in" "$(grep -F 'ZCode' "$ROOT/doctor.out" | head -1)"
fi
if grep -F -q -- "out of date (user)" "$ROOT/doctor.out"; then
  bad "doctor does not report ZCode out of date" "still says out of date after the first integrate"
else
  ok "doctor does not report ZCode out of date"
fi

cp "$ROOT/user/.zcode/cli/config.json" "$ROOT/config.before.json"
run integrate zcode --scope user > "$ROOT/second.out" 2>&1
CODE=$?
if [ "$CODE" -eq 0 ]; then
  ok "second integrate zcode exits 0"
else
  bad "second integrate zcode exits 0" "exit $CODE: $(cat "$ROOT/second.out")"
fi
if grep -E "config\\.json.*up to date|up to date.*config\\.json" "$ROOT/second.out" >/dev/null 2>&1; then
  ok "second integrate reports the hooks file up to date"
else
  bad "second integrate reports the hooks file up to date" "$(grep -F 'config.json' "$ROOT/second.out" | head -1)"
fi
if cmp -s "$ROOT/config.before.json" "$ROOT/user/.zcode/cli/config.json"; then
  ok "second integrate leaves the hooks file byte for byte"
else
  bad "second integrate leaves the hooks file byte for byte" "config.json changed on the second run"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on zcode integrate\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
