#!/bin/sh
# Make the annotated-free release commit for a reviewed commit of main: the tree without the
# experiment fixtures and the Android app, parented on the reviewed commit. Same message as the
# Release workflow (`Package Harness X without experiments and the Android app`).
# Prints the release commit id. Needs a git repository (the caller's clone of the repository).
set -eu
die() { printf 'release-tag: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 1 ] || die "usage: $0 <commit>"
commit=$1
root=$(git rev-parse --show-toplevel 2>/dev/null) || die "not in a git repository"
cd "$root"
printf '%s' "$commit" | grep -Eqx '[0-9a-f]{40}' || die "not the full id of a commit: $commit"
version="$(git show "$commit:rust/Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p')"
[ -n "$version" ] || die "no version in rust/Cargo.toml at $commit"
tree="$(sh "$(dirname "$0")/orca-release-tree.sh" "$commit")"
release="$(git commit-tree "$tree" -p "$commit" -m "Package Harness ${version} without experiments and the Android app")"
printf '%s\n' "$release"
