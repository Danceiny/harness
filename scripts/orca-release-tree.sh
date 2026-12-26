#!/bin/sh
# Print the Git tree for an Orca release, never a commit or tag. Run make verify
# on the full source commit: some integration tests need the experiment fixtures.
set -eu
die() { printf 'orca-release-tree: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 1 ] || die "usage: $0 <reviewed-commit>"
root=$(git rev-parse --show-toplevel)
cd "$root"
commit=$(git rev-parse --verify --end-of-options "$1^{commit}") || die 'expected a commit'
tmp=$(mktemp -d "${TMPDIR:-/tmp}/orca-tree.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

# Build only from committed blobs, including on a sparse or dirty checkout.
# A private, initially absent index keeps staged edits out of both directions.
export GIT_INDEX_FILE="$tmp/index"
index_git() { git -c core.splitIndex=false -c core.sparseCheckout=false -c index.sparse=false "$@"; }
index_git read-tree "$commit"
# The Android app is built from main and brings Gradle's wrapper jar, which Orca refuses.
git ls-tree -rz --name-only "$commit" -- experiments/ apps/android/ > "$tmp/omit"
index_git update-index --force-remove -z --stdin < "$tmp/omit"
tree=$(index_git write-tree)
git diff-tree --quiet -r "$commit" "$tree" -- . ':(exclude,top)experiments/**' \
    ':(exclude,top)apps/android/**' ||
    die 'release differs from source outside experiments/ and apps/android/'

# Orca counts directories as entries and each path's uncompressed blob size.
# Git quotes unusual names, so an embedded newline cannot forge another entry.
git ls-tree -r -t -l "$tree" > "$tmp/entries"
awk '
    $1 != "040000" && $1 != "100644" && $1 != "100755" {
        print "unsupported Git entry (symlink or submodule): " $0
        bad=1
    }
    $5 == "experiments" || $5 == "apps/android" { print $5 " was not excluded"; bad=1 }
    $2 == "blob" { file[$5]=1; bytes+=$4 }
    END {
        if (NR > 2000) { print "Orca 2000-entry limit exceeded: " NR; bad=1 }
        if (bytes > 50*1024*1024) { print "Orca 50 MiB limit exceeded: " bytes " bytes"; bad=1 }
        required = ".github/workflows/release.yml LICENSE install.sh orca-plugin.json " \
            "orca/src/commands.ts orca/src/panel.tsx orca/src/worker.ts orca/src/version.ts orca/assets/cover.jpg " \
            "rust/Cargo.toml rust/Cargo.lock rust/build.rs rust/src/main.rs rust/src/lib.rs " \
            "rust/.cargo/config.toml rust/crates/harness-bridge/Cargo.toml rust/tests/distribution.rs " \
            ".claude-plugin/plugin.json skills/harness/SKILL.md hooks/hooks.json hooks/register.tsx"
        n=split(required, names, " ")
        for (i=1; i<=n; i++) if (!(names[i] in file)) {
            print "missing required file: " names[i]; bad=1
        }
        exit bad
    }
' "$tmp/entries" >&2

# Orca's catalog drops a plugin whose release holds a binary file, and keeps saying so only in its
# own status.json. PNG and JPEG pictures are the only ones it has been seen to accept.
empty=$(git hash-object -t tree /dev/null)
git diff-tree -r --numstat --no-renames --no-textconv "$empty" "$tree" > "$tmp/numstat"
awk -F '\t' '
    $1 == "-" && tolower($3) !~ /\.(png|jpg|jpeg)"?$/ { print "Orca refuses binary files: " $3; bad=1 }
    END { exit bad }
' "$tmp/numstat" >&2

printf '%s\n' "$tree"
