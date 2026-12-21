#!/bin/sh
# Check that the seller-workflow org pack is bound by the project contract and named
# in the session brief (issue #35, SELL-04). The pack itself is plain files under
# experiments/sell-04/pack; nothing of it is compiled into the Rust core.
# Usage: HARNESS_BIN=<harness binary> sh check_pack_binding.sh
set -eu
BIN="${HARNESS_BIN:-harness}"
if [ ! -x "$BIN" ] && ! command -v "$BIN" >/dev/null 2>&1; then
  echo "check_pack_binding: no harness binary (set HARNESS_BIN or put harness on PATH)" >&2
  exit 2
fi
grep -F -q 'remote = "experiments/sell-04/pack"' .harness/project.toml || {
  echo "pack_binding=missing [packs].remote" >&2; exit 1; }
grep -F -q 'ids = ["seller-workflow"]' .harness/project.toml || {
  echo "pack_binding=missing [domains].ids" >&2; exit 1; }
test -f experiments/sell-04/pack/manifest.toml || {
  echo "pack_binding=missing manifest.toml" >&2; exit 1; }
OUT="$("$BIN" brief 2>&1)" || { echo "pack_binding=brief failed: $OUT" >&2; exit 1; }
case "$OUT" in
  *"domain packs: seller-workflow"*) ;;
  *) echo "pack_binding=brief does not name seller-workflow" >&2; exit 1 ;;
esac
echo "pack_binding=ok pack=seller-workflow brief=yes"
