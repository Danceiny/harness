#!/bin/sh
# Orca recursively imports every *.test.tsx under the plugin root. Other hosts
# such as Claude Code supply their own modules, so give Orca only its sources.
set -eu
cd "$(dirname "$0")/.."
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/orca"
cp orca-plugin.json "$box/"
cp -R orca/src orca/assets "$box/orca/"
mkdir -p "$box/apps/desktop"
cp -R apps/desktop/ui apps/desktop/tauri.conf.json "$box/apps/desktop/"
node --test orca/desk.test.mjs
orca plugin validate "$box" --json
orca plugin check "$box" --json
orca plugin test "$box" --json
