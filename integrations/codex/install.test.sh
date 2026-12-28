#!/usr/bin/env bash
# Offline test for integrations/codex/install.sh: a scratch HOME, a throwaway checkout and stub
# node/npm/codex executables. Never touches the real home or the real codex CLI.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d "${TMPDIR:-/tmp}/codex-install-test.XXXXXX")"
trap 'rm -rf "$T"' EXIT
T="$(cd "$T" && pwd -P)"

fail() { printf 'install.test.sh: FAIL: %s\n' "$*" >&2; exit 1; }
pass() { printf 'ok - %s\n' "$*"; }

mkdir -p "$T/home/.harness/engineers/default" "$T/bin" "$T/repo/integrations/codex"
# Copy the tracked files only: node_modules would take minutes and is not in HEAD anyway.
(cd "$HERE" && tar -cf - --exclude node_modules .) | tar -xf - -C "$T/repo/integrations/codex"
(
  cd "$T/repo"
  git init -q -b main
  git -c user.name=t -c user.email=t@example.invalid add -A
  git -c user.name=t -c user.email=t@example.invalid commit -q -m init
)
SHORT="$(git -C "$T/repo" rev-parse --short=7 HEAD)"

cat > "$T/bin/codex" <<'SH'
#!/bin/sh
echo "codex $*" >> "$CODEX_LOG"
case "$1 $2" in
  "mcp remove") exit 1 ;; # no previous entry: failure is ignored
  "mcp add") echo "$@" > "$CODEX_ADD_LOG"; exit 0 ;;
  "mcp get") echo "harness_approval"; echo "  enabled: true"; exit 0 ;;
esac
exit 0
SH
cat > "$T/bin/node" <<'SH'
#!/bin/sh
if [ "$1" = "-p" ]; then echo "/stub/node"; exit 0; fi
exit 0
SH
cat > "$T/bin/npm" <<'SH'
#!/bin/sh
echo "npm $*" >> "$CODEX_LOG"
exit 0
SH
cat > "$T/bin/fakeharness" <<'SH'
#!/bin/sh
echo "harness 0.2.3"
SH
chmod +x "$T/bin/"*

run_install() {
  # HARNESS_HOME as well as HOME: install.sh reads engineer.toml from HARNESS_HOME when the caller
  # sets it, ahead of HOME. CONTRIBUTING tells you to export one, and a gate run under `harness
  # prove` sets one too, so without this line the test reads the caller's home, not its scratch one.
  HOME="$T/home" HARNESS_HOME="$T/home/.harness" PATH="$T/bin:$PATH" CODEX_LOG="$T/codex.log" \
    CODEX_ADD_LOG="$T/add.log" sh "$HERE/install.sh" --root "$T/repo" --binary "$T/bin/fakeharness" "$@"
}

# 1. Without the codex channel the installer refuses, names the line to add, and edits nothing.
printf '[engineer]\nname = "default"\n\n[auth]\nchannels = ["test"]\n' \
  > "$T/home/.harness/engineers/default/engineer.toml"
BEFORE="$(cat "$T/home/.harness/engineers/default/engineer.toml")"
set +e
OUT="$(run_install --dry-run 2>&1)"
STATUS=$?
set -e
[ "$STATUS" -ne 0 ] || fail "missing channel must exit non-zero"
printf '%s' "$OUT" | grep -qF 'channels = ["test", "codex"]' || fail "expected the exact line to add: $OUT"
[ "$(cat "$T/home/.harness/engineers/default/engineer.toml")" = "$BEFORE" ] || fail "engineer.toml was edited"
[ ! -e "$T/home/.local/share/harness/codex-approval" ] || fail "dry run wrote the bundle"
pass "missing codex channel is refused with the line to add, file untouched"

# 2. With the channel present, --dry-run plans and writes nothing.
printf '[auth]\nchannels = ["codex"]\n' > "$T/home/.harness/engineers/default/engineer.toml"
OUT="$(run_install --dry-run)"
printf '%s' "$OUT" | grep -qF "codex-approval/$SHORT" || fail "dry run does not name the bundle: $OUT"
[ ! -e "$T/home/.local/share/harness/codex-approval" ] || fail "dry run wrote the bundle"
pass "dry run writes nothing"

# 3. A real run installs the bundle, wires codex, and prints sha256 and version.
OUT="$(run_install)"
DEST="$T/home/.local/share/harness/codex-approval/$SHORT"
[ -x "$DEST/harness" ] || fail "binary not installed at $DEST/harness"
[ -f "$DEST/integrations/codex/host.mjs" ] || fail "host.mjs not extracted"
[ -f "$DEST/integrations/codex/package-lock.json" ] || fail "package-lock.json not extracted"
[ "$(stat -f '%Lp' "$DEST" 2>/dev/null || stat -c '%a' "$DEST")" = "700" ] || fail "bundle dir is not 0700"
[ "$(stat -f '%Lp' "$DEST/harness" 2>/dev/null || stat -c '%a' "$DEST/harness")" = "700" ] || fail "binary is not 0700"
grep -qF "npm ci --prefix $DEST/integrations/codex --ignore-scripts --no-audit --no-fund" "$T/codex.log" \
  || fail "npm ci was not run in the bundle"
grep -qF "codex mcp remove harness_approval" "$T/codex.log" || fail "the previous entry was not removed first"
[ "$(cat "$T/add.log")" = "mcp add harness_approval --env HARNESS_HUMAN_CHANNEL=codex -- /stub/node $DEST/integrations/codex/host.mjs $DEST/harness $T/repo" ] \
  || fail "unexpected codex mcp add: $(cat "$T/add.log")"
grep -qF "codex mcp get harness_approval" "$T/codex.log" || fail "codex mcp get was not printed"
if command -v sha256sum >/dev/null 2>&1; then
  DIGEST="$(sha256sum "$DEST/harness" | awk '{print $1}')"
else
  DIGEST="$(shasum -a 256 "$DEST/harness" | awk '{print $1}')"
fi
printf '%s' "$OUT" | grep -qF "sha256: $DIGEST" || fail "sha256 is not printed: $OUT"
printf '%s' "$OUT" | grep -qF "version: harness 0.2.3" || fail "version is not printed: $OUT"
[ -z "$(find "$T/home/.local/share/harness/codex-approval" -name '.stage.*' -print)" ] \
  || fail "a staging directory was left behind"
pass "bundle installed (0700), npm ci run, harness_approval wired, sha256 and version printed"

printf 'install.test.sh: all checks passed\n'
