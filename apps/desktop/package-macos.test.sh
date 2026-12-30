#!/bin/bash
# Run the real installer, disk image, and detached signing steps with tiny binaries.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" HARNESS_HOME="$work/state"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset CARGO_BUILD_TARGET HARNESS_UPDATE_PRIVATE_KEY HARNESS_UPDATE_PUBLIC_KEY
mkdir -p "$HOME/bin" "$work/apps/desktop/icons" "$work/rust"
cp Cargo.toml tauri.conf.json Install.command EnableApprovals.command package-macos.sh "$work/apps/desktop/"
cp icons/icon.png "$work/apps/desktop/icons/"
cd "$work/apps/desktop"
git init -q
git -c user.name=Test -c user.email=test@example.invalid commit -q --allow-empty -m fixture
export PATH="$HOME/bin:$PATH"
cat > "$HOME/bin/cargo" <<'SH'
#!/bin/bash
set -eu
[[ -z ${HARNESS_UPDATE_PRIVATE_KEY:-} ]]
case "$*" in
  *" --bin harness-desktop "*) out=target/release/harness-desktop ;;
  *" --bin harness "*) out=../../rust/target/release/harness ;;
  *) exit 1 ;;
esac
mkdir -p "$(dirname "$out")"
python3 - <<'PY' | cc -xc - -o "$out"
import json, os
print("const char *key =", json.dumps(os.environ.get("HARNESS_UPDATE_PUBLIC_KEY", "")), ";")
print("int main(void) { return 0; }")
PY
SH
chmod +x "$HOME/bin/cargo"
archive="dist/Harness-$(uname -m).app.zip"
private=$(/usr/bin/openssl genrsa 2048 2>/dev/null)
public=$(printf '%s\n' "$private" | /usr/bin/openssl rsa -pubout 2>/dev/null)
export HARNESS_UPDATE_PUBLIC_KEY="$public"
./package-macos.sh
[[ ! -e $archive && ! -e $archive.sig ]]
if ./package-macos.sh --sign-update; then exit 1; fi
other=$(/usr/bin/openssl genrsa 2048 2>/dev/null)
if HARNESS_UPDATE_PRIVATE_KEY="$other" ./package-macos.sh --sign-update; then exit 1; fi
[[ ! -e $archive && ! -e $archive.sig ]]
HARNESS_UPDATE_PRIVATE_KEY="$private" ./package-macos.sh --sign-update
verify() {
  /usr/bin/openssl dgst -sha256 -verify <(printf '%s\n' "$public") -signature "$archive.sig" "$archive"
}
verify
printf x >> "$archive"
if verify; then exit 1; fi
unset HARNESS_UPDATE_PUBLIC_KEY
./package-macos.sh
[[ ! -e $archive && ! -e $archive.sig ]]
echo "Desktop packaging and signature checks passed."
