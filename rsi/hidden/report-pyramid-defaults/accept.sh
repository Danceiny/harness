#!/bin/sh
# Hidden acceptance assertions for seed report-pyramid-defaults.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-report.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/home" "$ROOT/repo" "$ROOT/user/nowhere"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
lint() {  # lint NAME EXPECT(pass|fail) NEEDLE; text on stdin
  name="$1"; expect="$2"; needle="$3"
  run report lint - > "$ROOT/lint.out" 2> "$ROOT/lint.err"
  code=$?
  if [ "$expect" = pass ]; then
    if [ "$code" -eq 0 ]; then ok "report lint: $name is accepted"; else bad "report lint: $name is accepted" "exit $code: $(cat "$ROOT/lint.out" "$ROOT/lint.err")"; fi
  else
    if [ "$code" -ne 0 ] && grep -F -q -- "$needle" "$ROOT/lint.out"; then
      ok "report lint: $name is refused ($needle)"
    elif [ "$code" -eq 0 ]; then
      bad "report lint: $name is refused" "exit 0: $(cat "$ROOT/lint.out")"
    else
      bad "report lint: $name is refused" "exit $code without '$needle': $(cat "$ROOT/lint.out" "$ROOT/lint.err")"
    fi
  fi
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

# 1. Six bold key points is one past a default of five (the old default allowed seven).
printf '%s\n' 'Done. **a** **b** **c** **d** **e** **f**' > "$ROOT/six.md"
lint "six bold key points" fail "keep at most 5" < "$ROOT/six.md"

# 2. A conclusion of 210 characters is past a default lead of 200 (the old default was 240).
awk 'BEGIN { for (i = 0; i < 210; i++) printf "a"; print " **x**" }' > "$ROOT/lead.md"
lint "a 210-character conclusion" fail "conclusion must fit in 200" < "$ROOT/lead.md"

# 3. A prose paragraph of 700 characters is past a default layer of 600; the old code had no layer limit.
printf 'Done. **x**\n\n' > "$ROOT/layer.md"
awk 'BEGIN { for (i = 0; i < 700; i++) printf "a"; printf "\n" }' >> "$ROOT/layer.md"
lint "a 700-character prose paragraph" fail "a layer is at most 600" < "$ROOT/layer.md"

# 4. A list of the same width is rows, not a wall: it stays accepted.
printf 'Done. **x**\n\n- ' > "$ROOT/list.md"
awk 'BEGIN { for (i = 0; i < 700; i++) printf "a"; printf "\n" }' >> "$ROOT/list.md"
lint "a 700-character list layer" pass "" < "$ROOT/list.md"

# 5. The skeleton states the new defaults.
run report --for engineer > "$ROOT/skeleton.out" 2> "$ROOT/skeleton.err"
if grep -F -q -- "at most 200" "$ROOT/skeleton.out" && grep -F -q -- "at most 5" "$ROOT/skeleton.out"; then
  ok "report skeleton states the conclusion 200 and highlight 5 defaults"
else
  bad "report skeleton states the conclusion 200 and highlight 5 defaults" "$(head -3 "$ROOT/skeleton.out")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on report defaults\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
