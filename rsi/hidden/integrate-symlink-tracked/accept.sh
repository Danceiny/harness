#!/bin/sh
# Hidden acceptance assertions for seed integrate-symlink-tracked.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-symlink.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/home" "$ROOT/user/nowhere"
MARK='<!-- harness:begin -->'

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {  # run <repo> <args...>
  repo="$1"; shift
  (cd "$repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/home" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z \
    HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}
git_in() { repo="$1"; shift; (cd "$repo" && git -c user.name=test -c user.email=test@example.invalid "$@"); }

# A scratch repository whose AGENTS.md is a symlink to docs/ENTRY.md.
# $2 = commit (tracked target) or leave the tree uncommitted (untracked target).
make_repo() {  # make_repo <name> <tracked|untracked|regular>
  repo="$ROOT/$1"
  mkdir -p "$repo/docs"
  (cd "$repo" && git init -q -b main) || exit 2
  if [ "$2" = regular ]; then
    printf '# Project rules\n' > "$repo/AGENTS.md"
  else
    printf '# entry\n' > "$repo/docs/ENTRY.md"
    (cd "$repo" && ln -s docs/ENTRY.md AGENTS.md) || exit 2
  fi
  printf 'app\n' > "$repo/app.txt"
  if [ "$2" = untracked ]; then
    git_in "$repo" add app.txt > /dev/null 2>&1 || exit 2
  else
    git_in "$repo" add -A > /dev/null 2>&1 || exit 2
  fi
  git_in "$repo" commit -q -m init > /dev/null 2>&1 || exit 2
  run "$repo" init --name seed --id "seed-$1" > "$ROOT/init-$1.log" 2>&1 \
    || { echo "accept: harness init failed in $1: $(cat "$ROOT/init-$1.log")" >&2; exit 2; }
  printf '%s' "$repo"
}

run "$ROOT" setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

# --- 1. A symlink to a tracked file: refused, and the tracked file is left alone. -------------
tracked="$(make_repo tracked tracked)"
before="$(cat "$tracked/docs/ENTRY.md")"

run "$tracked" integrate claude --scope project --dry-run > "$ROOT/dry.out" 2> "$ROOT/dry.err"
dry=$?
if [ "$dry" -eq 0 ] && grep -F -q -- "ENTRY.md" "$ROOT/dry.out"; then
  ok "the dry run names the tracked file behind the symlink"
else
  bad "the dry run names the tracked file behind the symlink" "exit $dry: $(cat "$ROOT/dry.out" "$ROOT/dry.err")"
fi

run "$tracked" integrate claude --scope project > "$ROOT/write.out" 2> "$ROOT/write.err"
code=$?
if [ "$code" -ne 0 ]; then
  ok "a project integration over a symlink to a tracked file is refused"
else
  bad "a project integration over a symlink to a tracked file is refused" "exit 0: $(cat "$ROOT/write.out")"
fi
if [ "$(cat "$tracked/docs/ENTRY.md")" = "$before" ]; then
  ok "the tracked file behind the symlink keeps its bytes"
else
  bad "the tracked file behind the symlink keeps its bytes" "$(head -c 200 "$tracked/docs/ENTRY.md")"
fi
if grep -F -q -- "$MARK" "$tracked/docs/ENTRY.md"; then
  bad "no contract marker is written into the tracked file" "the marker is in docs/ENTRY.md"
else
  ok "no contract marker is written into the tracked file"
fi
if [ -L "$tracked/AGENTS.md" ]; then
  ok "AGENTS.md is still a symlink"
else
  bad "AGENTS.md is still a symlink" "it is $(ls -ld "$tracked/AGENTS.md" 2>&1)"
fi
if git_in "$tracked" diff --quiet HEAD -- . > /dev/null 2>&1; then
  ok "no tracked file in the repository is modified"
else
  bad "no tracked file in the repository is modified" "$(git_in "$tracked" status --short)"
fi

# --- 2. A symlink whose target git does not track is still written. ----------------------------
untracked="$(make_repo untracked untracked)"
run "$untracked" integrate claude --scope project > "$ROOT/untracked.out" 2> "$ROOT/untracked.err"
code=$?
if [ "$code" -eq 0 ] && grep -F -q -- "$MARK" "$untracked/docs/ENTRY.md"; then
  ok "a symlink whose target is untracked still receives the contract"
else
  bad "a symlink whose target is untracked still receives the contract" \
    "exit $code: $(cat "$ROOT/untracked.out" "$ROOT/untracked.err")"
fi

# --- 3. A regular tracked AGENTS.md is still written. ------------------------------------------
regular="$(make_repo regular regular)"
run "$regular" integrate claude --scope project > "$ROOT/regular.out" 2> "$ROOT/regular.err"
code=$?
if [ "$code" -eq 0 ] && grep -F -q -- "$MARK" "$regular/AGENTS.md"; then
  ok "a regular tracked file still receives the contract"
else
  bad "a regular tracked file still receives the contract" \
    "exit $code: $(cat "$ROOT/regular.out" "$ROOT/regular.err")"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the symlinked contract target\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
