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
mkdir -p "$box/apps"
cp -R apps/workbench "$box/apps/"
if [ ! -x "${TEST_HARNESS_CLI:-target/debug/harness}" ]; then
  cargo build --locked --manifest-path rust/Cargo.toml --bin harness
fi
node --test orca/*.test.mjs
orca plugin validate "$box" --json
orca plugin check "$box" --json
orca plugin test "$box" --json
