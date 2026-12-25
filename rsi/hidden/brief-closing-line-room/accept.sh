#!/bin/sh
# Hidden acceptance assertions for seed brief-closing-line-room.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-brief-close.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/home" "$ROOT/repo" "$ROOT/user/nowhere"
CLOSES='Done is `harness done`, never a sentence.'

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name seed --id seed-brief > "$ROOT/init.log" 2>&1 \
  || { echo "accept: harness init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
run task new "Add retry to the publish step" --due 3h \
  --dod "a failing publish retries twice and the test proves it" > "$ROOT/task.log" 2>&1 \
  || { echo "accept: harness task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }

HHOME="$ROOT/home"
ENGINEER="$HHOME/engineers/default/engineer.toml"
[ -f "$ENGINEER" ] || { echo "accept: no engineer.toml at $ENGINEER" >&2; exit 2; }
cp "$ENGINEER" "$ROOT/engineer.shipped.toml"
budget() {  # budget <chars|shipped>
  if [ "$1" = shipped ]; then
    cp "$ROOT/engineer.shipped.toml" "$ENGINEER"
  else
    { cat "$ROOT/engineer.shipped.toml"; printf '\n[brief]\nmax_chars = %s\n' "$1"; } > "$ENGINEER"
  fi
  run brief > "$ROOT/brief.txt" 2> "$ROOT/brief.err"
}

# 1. The shipped settings: a task in hand, the brief closes with the closing line.
budget shipped
code=$?
if [ "$code" -eq 0 ] && tail -1 "$ROOT/brief.txt" | grep -F -q -- "$CLOSES"; then
  ok "with the shipped settings the brief's last line is the closing line"
else
  bad "with the shipped settings the brief's last line is the closing line" \
    "exit $code, last line: $(tail -1 "$ROOT/brief.txt")"
fi

# 2. A range of budgets, not only the default: the closing line keeps its room in each, and the
#    brief stays inside the budget it was given. The budgets are measured from this brief's own
#    size, so the assertion does not depend on how long the scratch paths are.
budget 100000 || { echo "accept: harness brief failed with a large budget" >&2; exit 2; }
full=$(wc -m < "$ROOT/brief.txt" | tr -d ' ')
closing=$(tail -1 "$ROOT/brief.txt" | wc -m | tr -d ' ')
budget 1 || { echo "accept: harness brief failed with a budget of 1" >&2; exit 2; }
must=$(wc -m < "$ROOT/brief.txt" | tr -d ' ')
cp "$ROOT/brief.txt" "$ROOT/mandatory.txt"
if [ "$full" -gt "$must" ] && [ "$closing" -gt 0 ]; then
  ok "the brief has optional lines above the closing line (full $full, mandatory $must)"
else
  bad "the brief has optional lines above the closing line" "full $full, mandatory $must"
fi
dropped=""
tight=""
for step in 0 60 140 220 300 420; do
  chars=$((must + closing + step))
  budget "$chars" || { echo "accept: harness brief failed at $chars: $(cat "$ROOT/brief.err")" >&2; exit 2; }
  tail -1 "$ROOT/brief.txt" | grep -F -q -- "$CLOSES" || dropped="$dropped +$step"
  count=$(wc -m < "$ROOT/brief.txt" | tr -d ' ')
  [ "$count" -lt "$full" ] || tight="$tight +$step($count)"
done
if [ -z "$dropped" ]; then
  ok "from the first budget that has room for it, the closing line is always the last line"
else
  bad "from the first budget that has room for it, the closing line is always the last line" \
    "dropped at:$dropped"
fi
if [ -z "$tight" ]; then
  ok "a budget below the full brief keeps the closing line by leaving an optional line out"
else
  bad "a budget below the full brief keeps the closing line by leaving an optional line out" \
    "nothing was left out at:$tight"
fi

# 3. A budget with no room for anything optional still prints what must stay.
budget 1 || { echo "accept: harness brief failed at 1: $(cat "$ROOT/brief.err")" >&2; exit 2; }
if grep -F -q -- "Add retry to the publish step" "$ROOT/brief.txt"; then
  ok "a budget with no room for anything optional still prints the lines that must stay"
else
  bad "a budget with no room for anything optional still prints the lines that must stay" \
    "$(cat "$ROOT/brief.txt")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the brief closing line\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
