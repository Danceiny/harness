#!/bin/sh
# Optional offline check in a disposable checkout, using real Cargo and CPython.
set -eu
bin="$PWD/target/debug/harness"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
export HARNESS_HOME="$tmp/home" CARGO_HOME="$tmp/cargo" CARGO_INCREMENTAL=1
unset HARNESS_RESOURCE_AUTOCLEAN HARNESS_RESOURCE_PARENT CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR PYTHONPYCACHEPREFIX
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q
printf '/target/\n__pycache__/\n' >.gitignore
mkdir src
printf '[package]\nname="sample"\nversion="0.1.0"\nedition="2021"\n' >Cargo.toml
echo 'fn main(){ println!("rust"); }' >src/main.rs
echo 'message = "python"' >sample.py
cargo build --offline
python3 -c 'import sys; sys.pycache_prefix=None; import sample; assert sample.message == "python"'
find target/debug/incremental __pycache__ -type f -exec touch -t 200101010101 {} +
graph=$(find target/debug/incremental -name dep-graph.bin | head -1)
pyc=$(find __pycache__ -name '*.pyc' | head -1)
test -s "$graph"
test -s "$pyc"
"$bin" resource prune --rust --python
"$bin" resource run -- cargo metadata --offline --format-version 1 --no-deps >/dev/null
test ! -e "$graph"
test -s "$pyc"
test "$(target/debug/sample)" = rust
"$bin" resource run -- python3 -c pass
test ! -e "$pyc"
python3 -c 'import sys; sys.pycache_prefix=None; import sample; assert sample.message == "python"'
test -s "$pyc"
echo '// force recompile' >>src/main.rs
cargo build --offline
test "$(target/debug/sample)" = rust
test -n "$(find target/debug/incremental -name dep-graph.bin)"
echo 'PASS: Rust and Python default pruning and offline rebuild'
