#!/bin/bash
# Build in a disposable home, then check the actual mounted image.
set -euo pipefail
# Keep the private PEM out of child process environments, including build scripts.
signing_key=${HARNESS_UPDATE_PRIVATE_KEY:-}
unset HARNESS_UPDATE_PRIVATE_KEY
case "${1:-}" in
  '') build=yes ;;
  --sign-update) build=no ;;
  *) echo "Usage: $0 [--sign-update]" >&2; exit 1 ;;
esac
cd "$(dirname "$0")"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
detach() {
  for delay in 1 2 3 4 5; do
    hdiutil detach "$work/mounted" && return 0
    # A failed eject can leave the volume already unmounted.
    rmdir "$work/mounted" 2>/dev/null && return 0
    [[ ! -e "$work/mounted" ]] && return 0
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
  test "$(plutil -extract CFBundleExecutable raw "$info")" = harness-desktop
  for binary in harness harness-desktop; do
    test -x "$app/Contents/MacOS/$binary"
    test "$(lipo -archs "$app/Contents/MacOS/$binary")" = "$arch"
  done
}
case "${CARGO_BUILD_TARGET:-}" in
  aarch64-apple-darwin) arch=arm64 ;;
  '') arch=$(uname -m); [[ $arch == arm64 ]] || { echo 'Packaging requires Apple Silicon' >&2; exit 1; } ;;
  *) exit 1 ;;
esac
name="Harness-$arch.dmg"
archive="Harness-$arch.app.zip"
if [[ $build == yes ]]; then
  ./Install.command --no-open
  ln -s /Applications "$HOME/Applications/Applications"
  image="$work/$name"
  hdiutil create -ov -volname Harness -srcfolder "$HOME/Applications" -format UDZO "$image"
else
  : "${signing_key:?Set HARNESS_UPDATE_PRIVATE_KEY to sign updates}"
  image="dist/$name"
  (cd dist && shasum -a 256 -c "$name.sha256")
fi
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mounted" "$image"
app="$work/mounted/Harness.app"
test "$(readlink "$work/mounted/Applications")" = /Applications
verify_app "$app"
ditto "$app" "$work/Harness.app"
detach
verify_app "$work/Harness.app"
if [[ $build == yes ]]; then
  if [[ $arch == "$(uname -m)" ]]; then
    "$work/Harness.app/Contents/MacOS/harness" board --json >/dev/null
  fi
  # Do not leave a previous release's update beside a new, unsigned build.
  rm -f "dist/$archive" "dist/$archive.sig"
  mv "$image" dist/
  (cd dist && shasum -a 256 "$name" > "$name.sha256" && shasum -a 256 -c "$name.sha256")
fi
if [[ -z $signing_key ]]; then exit 0; fi

: "${HARNESS_UPDATE_PUBLIC_KEY:?Build the DMG with HARNESS_UPDATE_PUBLIC_KEY first}"
printf '%s\n' "$HARNESS_UPDATE_PUBLIC_KEY" > "$work/public.pem"
bits=$(/usr/bin/openssl rsa -pubin -in "$work/public.pem" -noout -text |
  sed -n 's/.*(\([0-9]*\) bit).*/\1/p')
if [[ ${bits:-0} -lt 2048 ]]; then
  echo "Desktop updates require an RSA key of at least 2048 bits." >&2
  exit 1
fi
python3 - "$work/Harness.app/Contents/MacOS/harness-desktop" "$work/public.pem" <<'PY'
import pathlib, sys

binary, public = map(pathlib.Path, sys.argv[1:])
if public.read_bytes().strip() not in binary.read_bytes():
    sys.exit("The packaged app does not contain this update public key.")
PY
ditto -c -k --keepParent "$work/Harness.app" "$work/$archive"
ditto -x -k "$work/$archive" "$work/unpacked"
verify_app "$work/unpacked/Harness.app"
printf '%s\n' "$signing_key" | /usr/bin/openssl dgst -sha256 -sign /dev/stdin \
  -out "$work/$archive.sig" "$work/$archive"
/usr/bin/openssl dgst -sha256 -verify "$work/public.pem" \
  -signature "$work/$archive.sig" "$work/$archive"
mv "$work/$archive" "$work/$archive.sig" dist/
