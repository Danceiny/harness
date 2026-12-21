#!/bin/sh
# Build the three arm binaries of the RSI-002 comparison into experiments/rsi-002/bins/:
#   harness-base      2c27d83  the baseline (main before the owner-map gate 8b4c710)
#   harness-fix       8b4c710  the known fix (owner-map gate: a change across two owners needs an
#                              `## Owner map` section in the handoff)
#   harness-degraded  8b4c710 + degraded.patch (stop gate never refuses; the brief never names the
#                              task in hand)
# Usage: sh experiments/rsi-002/build-bins.sh [scratch-dir]
# Never touches the caller's HARNESS_HOME, HOME or ~/.harness.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
SCRATCH=${1:-${TMPDIR:-/tmp}/rsi-002-build}
TARGET="$SCRATCH/target"
CARGO=${CARGO:-cargo}
if ! command -v "$CARGO" >/dev/null 2>&1; then
  for candidate in "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo" "$HOME/.cargo/bin/cargo"; do
    if [ -x "$candidate" ]; then CARGO="$candidate"; break; fi
  done
fi
mkdir -p "$SCRATCH" "$HERE/bins"

build() { # name rev
  name=$1; rev=$2
  tree="$SCRATCH/tree-$name"
  rm -rf "$tree"; mkdir -p "$tree"
  git -C "$REPO" archive "$rev" | tar -x -C "$tree"
  # Archive entries carry the commit's mtimes; cargo would reuse a stale binary from another tree.
  find "$tree" -exec touch {} +
  (cd "$tree/rust" && CARGO_TARGET_DIR="$TARGET" "$CARGO" build --locked --offline --bin harness > "$SCRATCH/build-$name.log" 2>&1) \
    || { echo "build $name ($rev) failed; see $SCRATCH/build-$name.log" >&2; exit 1; }
  cp "$TARGET/debug/harness" "$HERE/bins/harness-$name"
  chmod +x "$HERE/bins/harness-$name"
  printf '%s\t%s\t%s\n' "$name" "$rev" "$(shasum -a 256 "$HERE/bins/harness-$name" | cut -d' ' -f1)"
}

echo "building into $HERE/bins (scratch $SCRATCH)"
build base 2c27d83
build fix 8b4c710

# degraded: the fix tree plus degraded.patch
tree="$SCRATCH/tree-degraded"
rm -rf "$tree"; mkdir -p "$tree"
git -C "$REPO" archive 8b4c710 | tar -x -C "$tree"
(cd "$tree" && git init -q && git apply "$HERE/degraded.patch")
find "$tree" -exec touch {} +
(cd "$tree/rust" && CARGO_TARGET_DIR="$TARGET" "$CARGO" build --locked --offline --bin harness > "$SCRATCH/build-degraded.log" 2>&1) \
  || { echo "build degraded failed; see $SCRATCH/build-degraded.log" >&2; exit 1; }
cp "$TARGET/debug/harness" "$HERE/bins/harness-degraded"
chmod +x "$HERE/bins/harness-degraded"
printf '%s\t%s\t%s\n' "degraded" "8b4c710+degraded.patch" "$(shasum -a 256 "$HERE/bins/harness-degraded" | cut -d' ' -f1)"
