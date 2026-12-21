#!/bin/sh
# Hidden acceptance assertions for seed brief-resume-budget-fits-levels (same problem group
# as brief-default-budget-fits-levels: the default brief budget is too small for its own lines).
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch directory of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-brief-resume.XXXXXX")" || exit 2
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
run init --verify "test -f app.txt" --id demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
git_repo "adopt harness" || exit 2
run task new "Add retry" --due 3h --dod "Retries proven" > "$ROOT/task.log" 2>&1 \
  || { echo "accept: task new failed: $(cat "$ROOT/task.log")" >&2; exit 2; }

# A resumed session puts one more line above the task; the tail must still fit.
run brief --source resume > "$ROOT/brief.out" 2> "$ROOT/brief.err"
CODE=$?
if [ "$CODE" -eq 0 ]; then
  ok "resumed brief exits 0"
else
  bad "resumed brief exits 0" "exit $CODE: $(cat "$ROOT/brief.err")"
fi
for needle in \
  "This session was resumed:" \
  "Task in hand:" \
  'Method: `harness playbook`' \
  'Done is `harness done`, never a sentence.'
do
  if grep -F -q -- "$needle" "$ROOT/brief.out"; then
    ok "resumed brief contains: $needle"
  else
    bad "resumed brief contains: $needle" "missing at the default budget"
  fi
done

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the resumed brief\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
