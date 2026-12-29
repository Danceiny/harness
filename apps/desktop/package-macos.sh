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
version=$(plutil -extract version raw tauri.conf.json)
build_number=$(plutil -extract bundle.macOS.bundleVersion raw tauri.conf.json)
revision=$(git rev-parse --short HEAD)
if [[ $version != "$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)" ]]; then
  echo "Desktop versions in Cargo.toml and tauri.conf.json disagree." >&2
  exit 1
fi
verify_app() {
  local app=$1 info="$1/Contents/Info.plist"
  codesign --verify --deep --strict "$app"
  codesign --verify --strict "$app/Contents/MacOS/harness"
  test "$(plutil -extract CFBundleIdentifier raw "$info")" = local.harness.desk
  test "$(plutil -extract CFBundleShortVersionString raw "$info")" = "$version"
  test "$(plutil -extract CFBundleVersion raw "$info")" = "$build_number"
  test "$(plutil -extract HarnessRevision raw "$info")" = "$revision"
  test "$(plutil -extract HarnessOrcaProtocol raw "$info")" = harness.orca/v1
  test "$(plutil -extract CFBundleExecutable raw "$info")" = harness-desktop
  for binary in harness harness-desktop; do
    test -x "$app/Contents/MacOS/$binary"
    test "$(lipo -archs "$app/Contents/MacOS/$binary")" = "$arch"
  done
}
./Install.command --no-open
ln -s /Applications "$HOME/Applications/Applications"
case "${CARGO_BUILD_TARGET:-}" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x86_64 ;;
  '') arch=$(uname -m) ;;
  *) exit 1 ;;
esac
name="Harness-$arch.dmg"
hdiutil create -ov -volname Harness -srcfolder "$HOME/Applications" -format UDZO "$work/$name"
hdiutil verify "$work/$name"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mounted" "$work/$name"
app="$work/mounted/Harness.app"
test "$(readlink "$work/mounted/Applications")" = /Applications
verify_app "$app"
ditto "$app" "$work/Harness.app"
detach
verify_app "$work/Harness.app"
if [[ $arch == "$(uname -m)" ]]; then
  "$work/Harness.app/Contents/MacOS/harness" board --json >/dev/null
fi
mv "$work/$name" dist/
cd dist
shasum -a 256 "$name" > "$name.sha256"
shasum -a 256 -c "$name.sha256"
