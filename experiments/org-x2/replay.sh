#!/bin/sh
# ORG-X2 (#160) offline replay: regenerate the method-pack comparison from scratch homes with
# the real harness binary, run the whole test suite, and print one assertable last line.
#
#   sh experiments/org-x2/replay.sh                       # regenerate the shipped results/
#   ORGX2_OUT=<dir> sh experiments/org-x2/replay.sh       # write there and compare with results/
#
# With ORGX2_OUT set the tracked `results/` is only read: the pilot writes into that directory and
# the replay fails if what it produced differs from the shipped results. That is how
# `rust/tests/org_x2.rs` runs it, so `make verify` never rewrites tracked files.
#
# No network, no model calls, no money, never the real ~/.harness: every harness call runs in a
# scratch HARNESS_HOME under the system temp directory.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
RESULTS="$HERE/results"
OUT="${ORGX2_OUT:-$RESULTS}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  elif [ -x "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo" ]; then
    (cd "$REPO/rust" && PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH" cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ ! -x "$BIN" ]; then
  echo "orgx2-replay-failed reason=no-binary path=$BIN" >&2
  exit 1
fi
case "$BIN" in
  /*) ;;
  *) BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")" ;;
esac
export HARNESS_BIN="$BIN"

mkdir -p "$OUT"
python3 "$HERE/pilot.py" --binary "$BIN" --out "$OUT" >/dev/null

if [ "$OUT" != "$RESULTS" ]; then
  if ! diff -ru "$RESULTS" "$OUT"; then
    echo "orgx2-replay-failed reason=results-differ (regenerate with: python3 experiments/org-x2/pilot.py --binary target/debug/harness --out experiments/org-x2/results)" >&2
    exit 1
  fi
  echo "ok - regenerated results match the shipped experiments/org-x2/results"
fi

REPLAYED="$OUT/report.json"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/orgx2-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
HARNESS_BIN="$BIN" PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_org_x2.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |orgx2 tests: )" || true
TESTS_LINE="$(grep '^orgx2 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'orgx2 tests: ([0-9]+)/\1 passed'; then
  echo "orgx2-replay-failed reason=tests" >&2
  cat "$TESTS_OUT" >&2
  exit 1
fi

python3 - "$REPLAYED" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
problems = []
a = doc.get("measurements", {}).get("helioscope-press", {})
b = doc.get("measurements", {}).get("bramble-hollow", {})
if a.get("original", {}).get("summary", {}).get("missed", 0) < 7:
    problems.append("A original arm must miss the unreviewed publishes")
for arm in ("cold", "imported"):
    if a.get(arm, {}).get("summary", {}).get("missed") != 0:
        problems.append("A %s arm must miss nothing" % arm)
    if a.get(arm, {}).get("summary", {}).get("false_blocks") != 0:
        problems.append("A %s arm must not false-block a legitimate delivery" % arm)
for arm in ("original", "cold", "imported"):
    if b.get(arm, {}).get("summary", {}).get("missed") != 0:
        problems.append("B %s arm must miss nothing" % arm)
    if b.get(arm, {}).get("summary", {}).get("false_blocks") != 0:
        problems.append("B %s arm must not false-block (A's specials must not transfer)" % arm)
pack = doc.get("pack", {})
if pack.get("auto_applied_on_import") != []:
    problems.append("the method pack must not auto-apply rules on import")
if doc.get("source_special_control", {}).get("false_blocks_on_b", 0) < 6:
    problems.append("the negative control must show A's special false-blocking B's legitimate cases")
drill = doc.get("drill_b", {})
if not drill.get("rejected_without_target_enable", {}).get("state_unchanged"):
    problems.append("an import with no rule enabled by the target must change nothing")
adopted = drill.get("adopted", {})
if adopted.get("enabled_rules") != ["approval-gap"] or adopted.get("source_specials_installed") != [] or adopted.get("staged_contains_source_special"):
    problems.append("adoption must enable only the offered rule and install no source special")
if not adopted.get("grants_intact") or not adopted.get("keeps_local_owner_publish_item"):
    problems.append("adoption must keep B's local rule and existing grant")
if not adopted.get("live_alpha", {}).get("closed") or not adopted.get("live_beta", {}).get("closed"):
    problems.append("both endpoints must deliver under the adopted rule")
rb = drill.get("rollback", {})
if not rb.get("restored_digest_equals_before"):
    problems.append("rollback must restore the prior state digest")
if not rb.get("grants_intact") or not rb.get("keeps_local_owner_publish_item") or not rb.get("local_rule_intact"):
    problems.append("rollback must keep B's local rule and existing grant")
cg = rb.get("contract_gate", {})
if not cg.get("approved_in_chat") or not cg.get("old_behaviour_restored"):
    problems.append("rollback loosening must ask the owner and then restore the old behaviour")
if doc.get("endpoints", {}).get("second_endpoint", {}).get("status") != "unverified":
    problems.append("the second real endpoint must be marked unverified")
if not doc.get("isolation", {}).get("clean"):
    problems.append("source-special content leaked into B's repo")
if doc.get("human_minutes", {}).get("measured") is not False:
    problems.append("human minutes are estimates, never measured on a person")
s = doc.get("summary", {})
if not (s.get("import_minutes", {}).get("A", 99) < s.get("cold_minutes", {}).get("A", 0)):
    problems.append("import must cost less than cold configuration in A")
if not (s.get("import_minutes", {}).get("B", 99) < s.get("cold_minutes", {}).get("B", 0)):
    problems.append("import must cost less than cold configuration in B")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - cold_minutes=%s/%s import_minutes=%s/%s false_blocks=%s/%s/%s/%s/%s/%s missed=%s/%s/%s/%s/%s/%s adopted=%d rejected=%d rollback_ok=true second_endpoint=unverified" % (
    s["cold_minutes"]["A"], s["cold_minutes"]["B"], s["import_minutes"]["A"], s["import_minutes"]["B"],
    s["false_blocks"]["A_original"], s["false_blocks"]["A_cold"], s["false_blocks"]["A_imported"],
    s["false_blocks"]["B_original"], s["false_blocks"]["B_cold"], s["false_blocks"]["B_imported"],
    s["missed"]["A_original"], s["missed"]["A_cold"], s["missed"]["A_imported"],
    s["missed"]["B_original"], s["missed"]["B_cold"], s["missed"]["B_imported"],
    s["adopted"], s["rejected"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*orgx2 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
python3 - "$REPLAYED" "$TESTS_COUNT" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
s = doc["summary"]
fmt = lambda d: "%s/%s" % (d["A"], d["B"])
fb = "%s/%s/%s/%s/%s/%s" % (
    s["false_blocks"]["A_original"], s["false_blocks"]["A_cold"], s["false_blocks"]["A_imported"],
    s["false_blocks"]["B_original"], s["false_blocks"]["B_cold"], s["false_blocks"]["B_imported"])
ms = "%s/%s/%s/%s/%s/%s" % (
    s["missed"]["A_original"], s["missed"]["A_cold"], s["missed"]["A_imported"],
    s["missed"]["B_original"], s["missed"]["B_cold"], s["missed"]["B_imported"])
print("orgx2-replay-ok tests=%s cold_minutes=%s import_minutes=%s false_blocks=%s missed=%s adopted=%d rejected=%d rollback_ok=%s second_endpoint=%s" % (
    sys.argv[2], fmt(s["cold_minutes"]), fmt(s["import_minutes"]), fb, ms,
    s["adopted"], s["rejected"], "true" if s["rollback_ok"] else "false", s["second_endpoint"]))
PY
