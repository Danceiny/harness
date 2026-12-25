#!/bin/sh
# Hidden acceptance assertions for seed disk-watermark-and-existing-cargo.
# Usage: sh accept.sh <path-to-harness-binary>
# Runs in a scratch home of its own; it never touches the real home.
# What it measures: the shape of what `resource disk` writes about an existing Cargo tree, and the
# doctor line about disk — the latter is a sentence of the machine it runs on, not behaviour.
set -u

BIN="${1:-}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "accept: usage: accept.sh <executable harness binary>" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-seed-disk.XXXXXX")" || exit 2
trap 'rm -rf "$ROOT"' EXIT HUP INT TERM
mkdir -p "$ROOT/user" "$ROOT/state" "$ROOT/repo" "$ROOT/user/nowhere"
mkdir -p "$ROOT/cargo/debug/deps" "$ROOT/cargo/debug/incremental" "$ROOT/cargo/debug/build"

FAILED=0
ok() { printf 'ok - %s\n' "$1"; }
bad() { printf 'not ok - %s: %s\n' "$1" "$2"; FAILED=$((FAILED + 1)); }
run() {
  (cd "$ROOT/repo" && env -i PATH="/usr/bin:/bin" HOME="$ROOT/user" HARNESS_HOME="$ROOT/state" \
    LANG=en_US.UTF-8 TZ=UTC HARNESS_APPLICATIONS="$ROOT/user/nowhere" GIT_CONFIG_NOSYSTEM=1 \
    GIT_CONFIG_GLOBAL="$ROOT/user/gitconfig" "$BIN" "$@")
}

printf 'app\n' > "$ROOT/repo/app.txt"
(cd "$ROOT/repo" && git init -q -b main && git -c user.name=test -c user.email=test@example.invalid add -A \
  && git -c user.name=test -c user.email=test@example.invalid commit -q -m init) || exit 2
run setup --name Ada --role "backend engineer" --id ada-test > "$ROOT/setup.log" 2>&1 \
  || { echo "accept: setup failed: $(cat "$ROOT/setup.log")" >&2; exit 2; }

# A Cargo build directory nobody here owns: what marks it as one is .rustc_info.json.
printf '{}\n' > "$ROOT/cargo/.rustc_info.json"
i=0; while [ "$i" -lt 40 ]; do printf 'a padding line that takes some bytes of its own\n' >> "$ROOT/cargo/debug/deps/libx.rlib"; i=$((i + 1)); done
printf 'incremental\n' > "$ROOT/cargo/debug/incremental/x.bin"

run resource disk --path "$ROOT/cargo" > "$ROOT/disk.out" 2> "$ROOT/disk.err"
code=$?
if [ "$code" -ne 0 ]; then
  bad "resource disk reports on the given path" "exit $code: $(head -c 200 "$ROOT/disk.err")"
else
  ok "resource disk reports on the given path"
fi

# 1. The tree is recognised and recognition grants nothing: it is listed, unmanaged, observed only.
if grep -F -q -- '"managed":false' "$ROOT/disk.out" && grep -F -q -- '"disposition":"observe_only"' "$ROOT/disk.out"; then
  ok "the existing Cargo tree is listed as observed only"
else
  bad "the existing Cargo tree is listed as observed only" "$(head -c 200 "$ROOT/disk.out")"
fi

# 2. Its profiles are measured apart, so a large deps tree cannot hide behind incremental.
if grep -F -q -- '"cargo_components"' "$ROOT/disk.out" \
  && grep -F -q -- 'debug/deps' "$ROOT/disk.out" \
  && grep -F -q -- 'debug/incremental' "$ROOT/disk.out"; then
  ok "the deps and incremental trees are measured apart"
else
  bad "the deps and incremental trees are measured apart" "$(head -c 200 "$ROOT/disk.out")"
fi

# 3. The doctor line about disk names the capacity it judges against, not a fixed number.
run doctor > "$ROOT/doctor.out" 2> "$ROOT/doctor.err"
if grep -i -- 'disk free' "$ROOT/doctor.out" | grep -F -q -- ' of ' \
  && grep -i -- 'disk free' "$ROOT/doctor.out" | grep -i -q -- 'capacity'; then
  ok "the doctor disk line names the capacity it judges against"
else
  bad "the doctor disk line names the capacity it judges against" "$(grep -i disk "$ROOT/doctor.out" | head -2)"
fi

if [ "$FAILED" -ne 0 ]; then
  printf '%s assertion(s) failed on the disk watermark and existing Cargo trees\n' "$FAILED"
  exit 1
fi
echo "all assertions passed"
exit 0
