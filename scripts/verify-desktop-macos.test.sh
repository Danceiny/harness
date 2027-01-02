#!/bin/sh
# Exercise admission and environment handling with a stand-in for make.
set -eu
cd "$(dirname "$0")/.."
script=./scripts/verify-desktop-macos.sh
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
export TMPDIR="$sandbox" PATH="$sandbox:$PATH" HOME="$sandbox/original"
export HARNESS_HOME="$HOME/real" HARNESS_PLACE_SLOT=test HARNESS_PLACE_SLOT_PID=1
export CARGO_HOME="$sandbox/cargo" RUSTUP_HOME="$sandbox/rustup"
cat >"$sandbox/ps" <<'SH'
#!/bin/sh
printf '12 Z sh scripts/rust-test.sh\n'
if [ -e "$TMPDIR/busy" ]; then printf '13 S sh ../scripts/rust-test.sh --part /tmp/test\n'; fi
SH
cat >"$sandbox/make" <<'SH'
#!/bin/sh
set -eu
test "$#" = 1 && test "$1" = verify || exit 90
test "$HOME" != "$TMPDIR/original"
test "$HARNESS_HOME" = "$HOME/.harness"
test -d "$HARNESS_HOME"
test "$CARGO_HOME" = "$TMPDIR/cargo"
test "$RUSTUP_HOME" = "$TMPDIR/rustup"
test "$HARNESS_PLACE_SLOTS $HARNESS_TEST_JOBS $RUST_TEST_THREADS" = '1 3 2'
test -z "${HARNESS_PLACE_SLOT-}${HARNESS_PLACE_SLOT_PID-}"
printf '%s\n' "$HOME" >"$TMPDIR/called"
exit "${MAKE_RESULT:-0}"
SH
chmod +x "$sandbox/ps" "$sandbox/make"
touch "$sandbox/busy"
rc=0
"$script" --wait-seconds 0 || rc=$?
test "$rc" = 75
test ! -f "$sandbox/called"
rm "$sandbox/busy"
"$script" --wait-seconds 0
test -s "$sandbox/called"
test ! -e "$(cat "$sandbox/called")"
rc=0
MAKE_RESULT=23 "$script" --wait-seconds 0 || rc=$?
test "$rc" = 23
echo "desktop preflight admission, isolation and exit status passed"
