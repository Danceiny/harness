#!/bin/bash
# Build in a disposable home, then check the actual mounted image.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
work=$(mktemp -d)
cleanup() {
  if mount | grep -Fq " on $work/mounted ("; then
    hdiutil detach "$work/mounted" || return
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
"$app/Contents/MacOS/harness" board --json >/dev/null
hdiutil detach "$work/mounted"
mv "$work/$name" dist/
cd dist
shasum -a 256 "$name" > "$name.sha256"
