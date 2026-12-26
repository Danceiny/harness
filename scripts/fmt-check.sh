#!/bin/sh
# The formatter, as a gate part: a ratchet, not a sweep.
#
# The crate is formatted with rustfmt's defaults (`rust/rustfmt.toml`). Most of it does not meet
# them yet, and `scripts/fmt-debt.txt` says which files those are. Paying that down rewrites 205
# of 247 files, which has to be coordinated with the branches in flight, so this part does not ask
# for it. It asks for one thing: that the set does not grow.
#
# Red when a file that is not on the list is unformatted — a file just added, or one that was
# clean and drifted. That second case is the one that happened: f5278adc hand-formatted five
# foundation files to the default, and with nothing watching them, three of the five had drifted
# back within eight days.
#
#   sh scripts/fmt-check.sh          what `make verify` runs as the `fmt` part
set -eu
cd "$(dirname "$0")/.."
root=$(pwd -P)
debt=scripts/fmt-debt.txt

command -v rustfmt >/dev/null 2>&1 ||
    { echo "fmt: rustfmt is not installed; run \`rustup component add rustfmt\`" >&2; exit 1; }
[ -f "$debt" ] || { echo "fmt: $debt is missing" >&2; exit 1; }

tmp=$(mktemp -d "${TMPDIR:-/tmp}/harness-fmt.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# `--check` writes nothing. Its exit status is 0 (all formatted) or 1 (some are not); anything else
# is rustfmt failing to run, which must not be read as "nothing to report".
code=0
(cd rust && cargo fmt --all --check -- --color=never) >"$tmp/raw" 2>"$tmp/err" || code=$?
if [ "$code" != 0 ] && [ "$code" != 1 ]; then
    echo "fmt: cargo fmt could not run (exit $code)" >&2
    cat "$tmp/err" >&2
    exit 1
fi

sed -n "s|^Diff in $root/\(.*\):[0-9][0-9]*:\$|\1|p" "$tmp/raw" | sort -u >"$tmp/dirty"
# A non-zero exit with nothing parsed out of it means the output stopped matching, not that the
# tree is clean: fail rather than report a ratchet that is reading nothing.
if [ "$code" = 1 ] && [ ! -s "$tmp/dirty" ]; then
    echo "fmt: cargo fmt reported changes but no file could be read from its output" >&2
    head -n 20 "$tmp/raw" >&2
    exit 1
fi
sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$debt" | sort -u >"$tmp/listed"

comm -23 "$tmp/dirty" "$tmp/listed" >"$tmp/grown"
comm -13 "$tmp/dirty" "$tmp/listed" >"$tmp/paid"

if [ -s "$tmp/grown" ]; then
    echo "fmt: $(wc -l <"$tmp/grown" | tr -d ' ') file(s) are not formatted and are not in $debt:"
    sed 's/^/    /' "$tmp/grown"
    echo
    echo "    Format each one on its own and commit that with your change:"
    echo "        rustfmt $(head -n 1 "$tmp/grown")"
    echo "    Do not run \`cargo fmt --all\`: that rewrites the whole tree (see $debt)."
    exit 1
fi

if [ -s "$tmp/paid" ]; then
    # Not a failure: a branch may format a file as a side effect, and holding that against it
    # would make paying the debt down the one thing the ratchet punishes.
    echo "note: $(wc -l <"$tmp/paid" | tr -d ' ') file(s) in $debt are formatted now; drop them from it:"
    sed 's/^/    /' "$tmp/paid"
fi
echo "fmt: $(wc -l <"$tmp/dirty" | tr -d ' ') of $(find rust -name '*.rs' -type f -not -path '*/target/*' | wc -l | tr -d ' ') files unformatted, none new"
