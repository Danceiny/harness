#!/bin/sh
# ORG-X1 (#159) offline replay: regenerate the export/import/replay results from a synthetic
# organization home with the real harness binary, run the whole test suite, and print one
# assertable last line.
#
#   sh experiments/org-x1/replay.sh                       # regenerate the shipped results/
#   ORGX1_OUT=<dir> sh experiments/org-x1/replay.sh       # write there and compare with results/
#
# With ORGX1_OUT set the tracked `results/` is only read: the pilot writes into that directory and
# the replay fails if what it produced differs from the shipped results. That is how
# `rust/tests/org_x1.rs` runs it, so `make verify` never rewrites tracked files.
#
# No network, no model calls, no money, never the real ~/.harness: every harness call runs in a
# scratch HARNESS_HOME under the system temp directory.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
RESULTS="$HERE/results"
OUT="${ORGX1_OUT:-$RESULTS}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ ! -x "$BIN" ]; then
  echo "orgx1-replay-failed reason=no-binary path=$BIN" >&2
  exit 1
fi
# absolute, so a test that runs a subprocess from another cwd still finds the binary
case "$BIN" in
  /*) ;;
  *) BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")" ;;
esac
export HARNESS_BIN="$BIN"

mkdir -p "$OUT"
python3 "$HERE/pilot.py" --binary "$BIN" --out "$OUT" >/dev/null

if [ "$OUT" != "$RESULTS" ]; then
  if ! diff -ru "$RESULTS" "$OUT"; then
    echo "orgx1-replay-failed reason=results-differ (regenerate with: python3 experiments/org-x1/pilot.py --binary target/debug/harness --out experiments/org-x1/results)" >&2
    exit 1
  fi
  echo "ok - regenerated results match the shipped experiments/org-x1/results byte for byte"
fi

REPLAYED="$OUT/report.json"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/orgx1-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT
HARNESS_BIN="$BIN" python3 "$HERE/tests/test_org_x1.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |orgx1 tests: )" || true
TESTS_LINE="$(grep '^orgx1 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'orgx1 tests: ([0-9]+)/\1 passed'; then
  echo "orgx1-replay-failed reason=tests" >&2
  cat "$TESTS_OUT" >&2
  exit 1
fi

python3 - "$REPLAYED" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
problems = []
exp, imp, idem = doc.get("export", {}), doc.get("import", {}), doc.get("idempotent", {})
if exp.get("counts", {}).get("included") != 4:
    problems.append("expected 4 included assets, got %r" % (exp.get("counts", {}).get("included"),))
for cls in ("raw-logs", "customer-data", "credentials", "authorizations", "old-pass-verdicts"):
    if exp.get("excluded_by_class", {}).get(cls, 0) <= 0:
        problems.append("no file excluded under %s" % cls)
for row in exp.get("excluded", []):
    if not row.get("reason") or not row.get("path"):
        problems.append("excluded row without path/reason: %r" % (row,))
if imp.get("action") != "imported" or not imp.get("ok") or not imp.get("replay_ok"):
    problems.append("import not ok: %r" % (imp.get("action"),))
if len(imp.get("replayed", [])) != 12 or not all(r.get("passed") for r in imp.get("replayed", [])):
    problems.append("replay cases not all passed")
if idem.get("action") != "noop" or not idem.get("same_state") or idem.get("state_digest") != imp.get("state_digest"):
    problems.append("second import is not an idempotent no-op")
if not all(c.get("action") == "refused" and c.get("state_unchanged") for c in doc.get("tamper", [])) or not doc.get("tamper"):
    problems.append("tamper not refused or state changed")
if not all(c.get("action") == "refused" and c.get("state_unchanged") for c in doc.get("conflicts", [])) or len(doc.get("conflicts", [])) < 2:
    problems.append("version conflict not refused or state changed")
if doc.get("upgrade", {}).get("action") != "upgraded" or not doc.get("upgrade", {}).get("replay_ok"):
    problems.append("upgrade failed")
leak = doc.get("leakage", {})
for key in ("customer-id", "customer-email", "publish-token", "private-marker", "old-verdict", "raw-log-line", "grant-note", "auth-record"):
    if leak.get(key):
        problems.append("leaked %s into the bundle" % key)
if not leak.get("all_excluded"):
    problems.append("not every exclusion class had a file")
if not doc.get("sensitive_refusal", {}).get("refused") or doc.get("sensitive_refusal", {}).get("value_echoed"):
    problems.append("sensitive export refusal failed")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - exported=%d excluded=%d replay=%d/%d tamper=%d conflict=%d upgrade=%s" % (
    exp["counts"]["included"], exp["counts"]["excluded"], len(imp["replayed"]), len(imp["replayed"]),
    len(doc["tamper"]), len(doc["conflicts"]), doc["upgrade"]["action"]))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*orgx1 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
EXPORTED="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["export"]["counts"]["included"])' "$REPLAYED")"
EXCLUDED="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["export"]["counts"]["excluded"])' "$REPLAYED")"
echo "orgx1-replay-ok tests=$TESTS_COUNT exported=$EXPORTED excluded=$EXCLUDED imported_ok=true idempotent=true tamper_refused=true"
