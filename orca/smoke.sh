#!/bin/sh
set -eu
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export HOME="$root" HARNESS_HOME="$root/.harness" CODEX_HOME="$root/.codex" CLAUDE_CONFIG_DIR="$root/.claude"
export PATH="$HOME/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin${RUST_BIN:+:$RUST_BIN}"
mkdir -p "$CODEX_HOME" "$CLAUDE_CONFIG_DIR" "$root/project"
git init -q "$root/project"
cd "$root/project"
sh -ec "$1"
test -x "$HOME/.local/bin/harness"
sh -ec "$2"
test -f .harness/project.toml
harness task new "Plugin smoke" --due 1h --dod "Exercise proof"
harness prove -- echo ok
harness brief
find "$CODEX_HOME" "$CLAUDE_CONFIG_DIR" -type f | head
test -f "$HOME/.local/share/harness/install.sh"
test -s "$CODEX_HOME/hooks.json"
test -s "$CLAUDE_CONFIG_DIR/settings.json"
test -s "$CODEX_HOME/skills/harness/SKILL.md"
test -s "$CLAUDE_CONFIG_DIR/skills/harness/SKILL.md"
if sh -ec "$1"; then exit 1; fi
echo 'Full install and project smoke passed'
