#!/bin/bash
# Build a self-contained Finder app. No sudo, shell profile changes or agent setup.
set -euo pipefail
cd "$(dirname "$0")"
fail() { echo "Harness: $*" >&2; exit 1; }
[[ $(uname -s) == Darwin ]] || fail "Requires macOS."
case "${1:-}" in
  --no-open) launch=no ;;
  '') launch=yes ;;
  *) fail "Usage: $0 [--no-open]" ;;
esac
# Finder launches Terminal with a different PATH on some installations.
if ! command -v cargo >/dev/null; then
  export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
fi
if ! command -v cargo >/dev/null && [[ -x "$HOME/.rustup/toolchains/stable-$(uname -m)-apple-darwin/bin/cargo" ]]; then
  export PATH="$HOME/.rustup/toolchains/stable-$(uname -m)-apple-darwin/bin:$PATH"
fi
command -v cargo >/dev/null || fail "Install stable Rust from https://rustup.rs and reopen Terminal."
xcrun --find clang >/dev/null || fail "Run xcode-select --install first."
dest="${HOME:?}/Applications"
app="$dest/Harness.app"
config=tauri.conf.json
id=$(plutil -extract identifier raw "$config")
version=$(plutil -extract version raw "$config")
# The preview used its marketing version (0.5.2) as the build number.
# Stable releases count builds independently, starting at 1.
build_number=$(plutil -extract bundle.macOS.bundleVersion raw "$config")
check_destination() {
  if [[ -e "$app" || -L "$app" ]]; then
    [[ ! -L "$app" && $(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist") == "$id" ]] ||
      fail "A different app occupies $app. Move it first."
    if pgrep -f "^.*/Harness[.]app/Contents/MacOS/harness-desktop( |$)" >/dev/null; then
      fail "Quit Harness with Command-Q before updating."
    fi
  fi
}
check_destination
profile=release
# CI can reuse its debug build.
if [[ ${HARNESS_DESKTOP_DEBUG:-} == 1 ]]; then profile=dev; fi
build() {
  cargo build --locked --manifest-path "$1/Cargo.toml" --bin "$2" --profile "$profile" --target-dir "$1/target"
}
echo "Building Harness and its CLI. The first build can take several minutes."
build . harness-desktop
build ../../rust harness
out=$profile
if [[ $profile == dev ]]; then out=debug; fi

out="${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}$out"
mkdir -p "$dest"
stage=$(mktemp -d "$dest/.harness.XXXXXXXX")
cleanup() {
  if [[ -d "$stage/previous.app" && ! -e "$app" ]]; then
    mv "$stage/previous.app" "$app" || return
  fi
  if [[ ! -e "$stage/previous.app" ]]; then rm -rf "$stage"; fi
}
trap cleanup EXIT
bundle="$stage/Harness.app"
contents="$bundle/Contents"
icons="$stage/Harness.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
cp "target/$out/harness-desktop" "../../rust/target/$out/harness" "$contents/MacOS/"
cp EnableApprovals.command "$contents/Resources/"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" icons/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  if [[ $size != 512 ]]; then
    sips -z "$((size*2))" "$((size*2))" icons/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
  fi
done
iconutil -c icns "$icons" -o "$contents/Resources/Harness.icns"
info="$contents/Info.plist"
plutil -create xml1 "$info"
field() { plutil -insert "$1" -string "$2" "$info"; }
field CFBundleIdentifier "$id"
field CFBundleName Harness
field NSAppleEventsUsageDescription "Open a new Terminal window for your selected project's statistics settings."
plutil -insert CFBundleURLTypes -json '[{"CFBundleURLName":"local.harness.desk.task","CFBundleURLSchemes":["harness-desk"]}]' "$info"
field CFBundleExecutable harness-desktop
field CFBundlePackageType APPL
field CFBundleIconFile Harness.icns
field CFBundleShortVersionString "$version"
field CFBundleVersion "$build_number"
field HarnessRevision "$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
codesign --force --sign - "$contents/MacOS/harness"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
check_destination
if [[ -d "$app" ]]; then mv "$app" "$stage/previous.app"; fi
mv "$bundle" "$app"
if [[ -d "$stage/previous.app" ]]; then rm -rf "$stage/previous.app"; fi
echo "Installed $app. Open Harness from Finder or Spotlight."
if [[ $launch == yes ]]; then open "$app"; fi
