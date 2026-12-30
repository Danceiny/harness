#!/bin/sh
# Run in a disposable repository, including the dirty index and invalid commits.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd -P)
script="$root/scripts/orca-release-tree.sh"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/orca-tree-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR
export HOME="$tmp/home" HARNESS_HOME="$tmp/home/.harness" GIT_CONFIG_NOSYSTEM=1
export GIT_CONFIG_GLOBAL=/dev/null
mkdir -p "$HARNESS_HOME"
git clone --quiet --local --shared --no-checkout "$root" "$tmp/repo"
cd "$tmp/repo"
base=$(git rev-parse HEAD)
# The private CLI shadows the global one. Check the actual source commit, even
# when both the plugin manifest and the full installer advertise the right tag.
pin=$(git show "$base:orca/src/commands.ts" | sed -n "s/^const workbenchRevision = '\([0-9a-f]\{40\}\)'$/\1/p")
version() { git show "$1:rust/Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p'; }
[ -n "$pin" ] && git merge-base --is-ancestor "$pin" "$base" ||
    { echo "Expected an immutable workbench CLI revision in release history" >&2; exit 1; }
expected=$(version "$base")
actual=$(version "$pin")
[ -n "$expected" ] && [ "$actual" = "$expected" ] ||
    { echo "Orca workbench CLI $actual at $pin does not match release $expected" >&2; exit 1; }

git read-tree "$base"
mkdir -p experiments
echo 'untouched experiment' > experiments/keep
git add -f experiments/keep
echo 'staged edit' > orca-plugin.json
git add orca-plugin.json
echo 'unstaged edit' > orca-plugin.json
cp .git/index "$tmp/original-index"

tree=$(sh "$script" "$base")
[ "$tree" = "$(sh "$script" HEAD)" ]
[ "$(git cat-file -t "$tree")" = tree ]
[ -z "$(git ls-tree "$tree" -- experiments apps/android)" ]
git diff-tree --exit-code -r "$base" "$tree" -- . ':(exclude,top)experiments/**' ':(exclude,top)apps/android/**'
for path in orca-plugin.json orca/src/version.ts rust/Cargo.toml install.sh .github/workflows/release.yml; do
    [ "$(git rev-parse "$base:$path")" = "$(git rev-parse "$tree:$path")" ]
done
cmp "$tmp/original-index" .git/index
[ "$(cat experiments/keep)" = 'untouched experiment' ]
[ "$(cat orca-plugin.json)" = 'unstaged edit' ]
[ "$(git rev-parse HEAD)" = "$base" ]

# These objects and the index used to manufacture them only exist in this clone.
reject() {
    fixture=$(git -c user.name=Test -c user.email=test@example.invalid commit-tree "$(git write-tree)" -m fixture)
    if sh "$script" "$fixture" > "$tmp/out" 2> "$tmp/err"; then
        echo "unexpectedly accepted $1" >&2; exit 1
    fi
    [ ! -s "$tmp/out" ]
    grep -F "$1" "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; exit 1; }
}
blob=$(git rev-parse "$base:LICENSE")
git read-tree "$tree"
git update-index --add --cacheinfo "120000,$blob,link"
reject 'symlink'
# Orca's catalog dropped 0.2.9 and 0.2.10 for one jar. A picture passes, as the cover does.
jar=$(printf 'PK\003\004\000\000' | git hash-object -w --stdin)
git read-tree "$tree"
git update-index --add --cacheinfo "100644,$jar,docs/picture.png"
picture=$(git -c user.name=Test -c user.email=test@example.invalid commit-tree "$(git write-tree)" -m picture)
[ "$(sh "$script" "$picture")" = "$(git write-tree)" ]
git update-index --add --cacheinfo "100644,$jar,tools/wrapper.jar"
reject 'Orca refuses binary files: tools/wrapper.jar'
git read-tree "$tree"
git update-index --force-remove orca/src/version.ts
reject 'missing required file: orca/src/version.ts'
git read-tree "$tree"
# Repeated blobs count once per path, even if Git stores only one copy.
large=$(dd if=/dev/zero bs=1048576 count=1 2>/dev/null | git hash-object -w --stdin)
awk -v blob="$large" 'BEGIN {
    for(i=0; i<51; i++) printf "100644 %s\tlarge/%02d\n", blob, i
}' | git update-index --index-info
reject '50 MiB limit exceeded'
git read-tree "$tree"
# Fill to 2000 including the directory. The next file must be rejected.
count=$(git ls-tree -r -t "$tree" | wc -l)
awk -v blob="$blob" -v n="$count" 'BEGIN {
    for(i=n+1; i<2000; i++) printf "100644 %s\tpadding/%04d\n", blob, i
}' | git update-index --index-info
limit=$(git -c user.name=Test -c user.email=test@example.invalid commit-tree "$(git write-tree)" -m limit)
[ "$(sh "$script" "$limit")" = "$(git write-tree)" ]
git update-index --add --cacheinfo "100644,$blob,extra"
reject '2000-entry limit exceeded: 2001'
echo "Orca release tree passed: $tree ($((count)) entries)"
