#!/bin/sh
# Hidden acceptance assertions for seed protected-push-needs-a-verified-commit.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: the pre-tool hook's exit code on a push command, before and after the commit
# has a verification run of its own. No message text, no machine path.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-push.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"
GIT="git -c user.name=test -c user.email=test@example.invalid"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
hook_code() {  # hook_code <bash command>
  printf '{"tool_name":"Bash","tool_input":{"command":"%s"},"tool_use_id":"t1","cwd":"%s"}' "$1" "$ROOT/repo" > "$ROOT/event.json"
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" hook pre-tool --agent codex \
    < "$ROOT/event.json" > "$ROOT/hook.out" 2> "$ROOT/hook.err")
  echo $?
}
stopped() {
  code=$(hook_code "$2")
  if [ "$code" -ne 0 ]; then ok "$1 does not run (exit $code)"
  else bad "$1 does not run" "exit 0"; fi
}
through() {
  code=$(hook_code "$2")
  if [ "$code" -eq 0 ]; then ok "$1 runs"
  else bad "$1 runs" "exit $code: $(head -c 200 "$ROOT/hook.err")"; fi
}

(cd "$ROOT" && git init -q --bare -b main origin.git) || exit 2
printf 'app\n' > "$ROOT/repo/app.txt"
printf '' > "$ROOT/repo/good"
(cd "$ROOT/repo" && git init -q -b main && $GIT add -A && $GIT commit -q -m init \
  && git remote add origin "$ROOT/origin.git") || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }
run init --name demo > "$ROOT/init.log" 2>&1 \
  || { echo "accept: init failed: $(cat "$ROOT/init.log")" >&2; exit 2; }
# The project states how it is verified, and the statement is in the commit.
printf '[project]\nid = "repo"\n\n[gates]\nverify = "test -f good"\n' > "$ROOT/repo/.harness/project.toml"
(cd "$ROOT/repo" && $GIT add -A && $GIT commit -q -m "a gate") || exit 2
HEAD="$(cd "$ROOT/repo" && git rev-parse HEAD)"

# 1-3. Nothing has verified this commit yet: a push to the protected branch must not run,
#      however it is spelled.
stopped "a push to main" "git push origin main"
stopped "a bare push" "git push"
stopped "a push of HEAD to main" "git push origin HEAD:main"

# 4-5. A branch nobody protects, and a push that writes nothing, are not that push.
through "a push to a topic branch" "git push origin HEAD:topic"
through "a dry run of the push to main" "git push --dry-run origin main"

# 6. With a verification run of this very commit on the record, the exact push runs.
run verify > "$ROOT/verify.log" 2>&1 || { echo "accept: harness verify failed: $(tail -3 "$ROOT/verify.log")" >&2; exit 2; }
through "the exact push of a verified commit" "git push origin $HEAD:refs/heads/main"

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on a push to a protected branch\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
