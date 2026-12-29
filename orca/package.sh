#!/bin/sh
# Stage only runtime assets. A working checkout also contains build and test
# outputs, often larger than Orca's entire plugin size limit.
set -eu
[ "$#" -eq 1 ] || { echo "usage: sh orca/package.sh NEW_DIRECTORY" >&2; exit 2; }
mkdir "$1"
dest=$(cd "$1" && pwd -P)
cd "$(dirname "$0")/.."
mkdir -p "$dest/orca/src" "$dest/apps/workbench"
cp orca-plugin.json LICENSE "$dest/"
cp -R orca/assets "$dest/orca/"
for file in orca/src/*.ts orca/src/*.tsx orca/src/*.mjs; do
  case "$file" in *.test.*) continue;; esac
  cp "$file" "$dest/orca/src/"
done
for file in apps/workbench/*.js apps/workbench/*.css apps/workbench/*.json \
            apps/workbench/*.svg apps/workbench/orca-panel.html; do
  cp "$file" "$dest/apps/workbench/"
done
