#!/bin/sh
# SELL-01 · three-minute reproducible demo of RSI-000 (issue #15; SELL-01 is issue #30).
#
# Rebuilds the pre-fix tree (cb50517) and the blind candidate (cb50517 + candidate.diff) in a
# scratch directory, runs the frozen assertions (experiments/rsi-000/assert_brief.py) on both,
# and checks that the candidate's diff equals the merged reference fix's code diff (2b710a9).
#
# Never touches the real harness home: assert_brief.py builds its own worlds under --root;
# builds go to ${SELL01_DEMO_DIR:-/tmp/sell-01-demo} (keep it short: the handoff path is printed in the
# brief, and a long root such as macOS $TMPDIR pushes the tail over the 1500-char budget).
# No network: --offline --locked; the start commit is fetched from this checkout (file://, --depth=1),
# so a shallow clone works as long as it reaches back to cb50517.
#
# Expected (exit 0 when the demo reproduces the recorded result, 1 otherwise):
#   old        exit 1, 20/23 passed (fails long/tail.skills, long/tail.method, long/tail.done)
#   candidate  exit 0, 23/23 passed
#   diff       candidate.diff == git diff 2b710a9^ 2b710a9 -- docs/configuration.md rust/src/brief.rs rust/src/config.rs
#
# Usage: sh experiments/sell-01/demo.sh [--keep]
set -u

START_SHA=cb505175c0f8cdbafaeee90572414bfe340c5d3c
REF_FIX=2b710a9ffbd4fcc3f885b39c1603b0418ee75895
REPO="$(cd "$(dirname "$0")/../.." && pwd -P)"
WORK="${SELL01_DEMO_DIR:-/tmp/sell-01-demo}"
ASSERT="$REPO/experiments/rsi-000/assert_brief.py"
CAND_DIFF="$REPO/experiments/rsi-000/candidate.diff"
KEEP=0
[ "${1:-}" = "--keep" ] && KEEP=1

if ! command -v cargo >/dev/null 2>&1; then
  PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
  export PATH
fi
command -v cargo >/dev/null 2>&1 || { echo "demo: cargo not found (put a Rust toolchain on PATH)"; exit 2; }
command -v python3 >/dev/null 2>&1 || { echo "demo: python3 not found"; exit 2; }

T0=$(date +%s)
now() { echo "[$(( $(date +%s) - T0 ))s] $*"; }

rm -rf "$WORK"
mkdir -p "$WORK" || exit 2

# A shallow checkout refuses to hand a commit to a plain `git fetch <path>` ("shallow roots are not
# allowed to be updated", exit 0, no FETCH_HEAD), so fetch the one commit by depth over file://: that
# works from a shallow and from a full clone alike. The checkout must still contain cb50517 and 2b710a9^.
for need in "$START_SHA" "${REF_FIX}^"; do
  git -C "$REPO" rev-parse -q --verify "$need^{commit}" >/dev/null 2>&1 || {
    echo "demo: $REPO does not contain $need (a shallow clone cut too short?): git fetch --unshallow, then rerun"
    exit 2
  }
done

build_tree() {  # $1 = name, $2 = 1 to apply the candidate diff; prints the binary path
  dir="$WORK/$1"
  git init -q "$dir" || return 1
  git -C "$dir" fetch -q --depth=1 "file://$REPO" "$START_SHA" 2>> "$WORK/$1-build.log" || return 1
  [ "$(git -C "$dir" rev-parse -q --verify 'FETCH_HEAD^{commit}')" = "$START_SHA" ] || return 1
  git -C "$dir" checkout -q -b "$1" FETCH_HEAD 2>> "$WORK/$1-build.log" || return 1
  if [ "$2" = "1" ]; then
    git -C "$dir" apply "$CAND_DIFF" || return 1
  fi
  ( cd "$dir/rust" && cargo build --locked --offline ) > "$WORK/$1-build.log" 2>&1 || return 1
  echo "$dir/target/debug/harness"
}

now "1/4 build old (cb50517)"
OLD_BIN=$(build_tree old 0) || { echo "demo: old build failed"; tail -20 "$WORK/old-build.log"; exit 1; }
now "2/4 build candidate (cb50517 + candidate.diff)"
CAND_BIN=$(build_tree candidate 1) || { echo "demo: candidate build failed"; tail -20 "$WORK/candidate-build.log"; exit 1; }

now "3/4 frozen assertions (23) on old, then on candidate"
python3 "$ASSERT" "$OLD_BIN" --root "$WORK/w-old" --out "$WORK/old.json" > /dev/null
OLD_EXIT=$?
python3 "$ASSERT" "$CAND_BIN" --root "$WORK/w-cand" --out "$WORK/candidate.json" > /dev/null
CAND_EXIT=$?

now "4/4 candidate diff vs merged reference fix 2b710a9 (code files)"
git -C "$REPO" diff "${REF_FIX}^" "$REF_FIX" -- docs/configuration.md rust/src/brief.rs rust/src/config.rs > "$WORK/reference-code.diff"
git -C "$WORK/candidate" diff > "$WORK/candidate-actual.diff"
DIFF_OK=1
cmp -s "$WORK/candidate-actual.diff" "$CAND_DIFF" || DIFF_OK=0
cmp -s "$WORK/reference-code.diff" "$CAND_DIFF" || DIFF_OK=0

python3 - "$WORK" "$OLD_EXIT" "$CAND_EXIT" "$DIFF_OK" "$(( $(date +%s) - T0 ))" <<'PY'
import json, sys
work, old_exit, cand_exit, diff_ok, secs = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4] == "1", sys.argv[5]
old = json.load(open(work + "/old.json"))
cand = json.load(open(work + "/candidate.json"))
def failed(d):
    return [a["id"] for v in d["variants"].values() for a in v["assertions"] if not a["ok"]]
print()
print("== RSI-000 frozen assertions (experiments/rsi-000/assert_brief.py)")
print("binary      exit  passed failed  long  control  budget  failed assertions")
for name, d, code in (("old", old, old_exit), ("candidate", cand, cand_exit)):
    print("%-10s  %4d  %5d  %5d  %4d  %7d  %6d  %s" % (
        name, code, d["passed"], d["failed"], d["variants"]["long"]["brief_chars"],
        d["variants"]["control"]["brief_chars"], d["variants"]["budget"]["brief_chars"],
        ", ".join(failed(d)) or "-"))
print()
print("candidate diff == merged fix 2b710a9 code diff: %s" % ("YES" if diff_ok else "NO"))
print("elapsed: %s s" % secs)
want_old = old_exit == 1 and old["passed"] == 20 and old["failed"] == 3
want_cand = cand_exit == 0 and cand["passed"] == 23 and cand["failed"] == 0
ok = want_old and want_cand and diff_ok
print("verdict: %s" % ("REPRODUCED (old 20/23 exit 1, candidate 23/23 exit 0, diff identical)" if ok else "NOT REPRODUCED"))
sys.exit(0 if ok else 1)
PY
RC=$?
if [ "$KEEP" = "0" ]; then rm -rf "$WORK"; else echo "kept: $WORK"; fi
exit $RC
