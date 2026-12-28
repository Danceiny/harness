#!/bin/bash
# Build in a disposable home, then check the actual mounted image.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
detach() {
  for delay in 1 2 3 4 5; do
    hdiutil detach "$work/mounted" && return 0
    sleep "$delay"
  done
  return 1
}
cleanup() {
  if mount | grep -F " on $work/mounted (" >/dev/null; then
    detach || return
  fi
  rm -rf "$work"
}
trap cleanup EXIT
export HOME="$work/home" HARNESS_HOME="$work/state"
mkdir -p "$HOME" "$work/mounted" dist
unset HARNESS_DESKTOP_DEBUG
./Install.command --no-open
ln -s /Applications "$HOME/Applications/Applications"
name="Harness-$(uname -m).dmg"
hdiutil create -ov -volname Harness -srcfolder "$HOME/Applications" -format UDZO "$work/$name"
hdiutil verify "$work/$name"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mounted" "$work/$name"
app="$work/mounted/Harness.app"
test "$(readlink "$work/mounted/Applications")" = /Applications
codesign --verify --deep --strict "$app"
test -x "$app/Contents/MacOS/harness-desktop"
ditto "$app" "$work/Harness.app"
detach
codesign --verify --deep --strict "$work/Harness.app"
"$work/Harness.app/Contents/MacOS/harness" board --json >/dev/null
mv "$work/$name" dist/
cd dist
shasum -a 256 "$name" > "$name.sha256"
