#!/bin/sh
# Taste RSI T04 (#144) offline replay: run the whole supply test suite (fake fetcher, fake clock,
# fake sleep; zero network), verify both committed real snapshots and their two-period change
# table twice (same digests, zero network), and print one assertable last line.
#
#   sh experiments/taste/supply/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-supply-ok tests=N/N sources=4 verified=<npm> coverage=<npm coverage> period2_new=<npm/wp/ph new> digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-supply-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-supply-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_supply.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste supply tests: )" || true
TESTS_LINE="$(grep '^taste supply tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste supply tests: ([0-9]+)/\1 passed'; then
  echo "taste-supply-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste supply tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Offline replay of the two committed real snapshots twice: same digests, zero network, all invariants.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-supply-failed reason=replay" >&2; exit 1; }
import json
import os
import sys

here = sys.argv[1]
sys.path.insert(0, here)
from supply_lib import replay, tables

snap1 = here + "/snapshots/2026-12-24"
snap2 = here + "/snapshots/2026-12-24T2"
runs = []
for _ in range(2):
    runs.append(replay.summary_counts(snap2, previous_dir=snap1))
s1, s2 = runs[0], runs[1]
if s1["replay_digest"] != s2["replay_digest"]:
    print("not ok - replay digest changed across two replays")
    sys.exit(1)
if s1["integrity"] or s2["integrity"]:
    print("not ok - integrity problems: %r %r" % (s1["integrity"], s2["integrity"]))
    sys.exit(1)
if s1["sources"] != 4:
    print("not ok - expected 4 fetchable sources, got %r" % (s1["sources"],))
    sys.exit(1)
if s1["npm_search_total"] != 1444 or s1["npm_verified"] != 25:
    print("not ok - npm numbers changed: total=%r verified=%r" % (s1["npm_search_total"], s1["npm_verified"]))
    sys.exit(1)
if s1["downloads_rows"] != 20:
    print("not ok - expected 20 npm download rows, got %r" % (s1["downloads_rows"],))
    sys.exit(1)
# Recompute the change table offline and confirm it equals the committed changes.json.
again = tables.diff_snapshots(snap1, snap2)
committed = json.load(open(snap2 + "/changes.json", encoding="utf-8"))
if again["changes_digest"] != committed["changes_digest"]:
    print("not ok - offline diff differs from committed changes.json: %s vs %s" % (
        again["changes_digest"], committed["changes_digest"]))
    sys.exit(1)
# Replay of period 1 alone also verifies its raw files and table.
solo = replay.summary_counts(snap1)
if solo["integrity"]:
    print("not ok - period-1 integrity problems: %r" % (solo["integrity"],))
    sys.exit(1)
p2new = s1["period2_new"]
p2upd = s1["period2_updated"]
p2exit = s1["period2_exited"]
print("ok - supply replay sources=%d npm_total=%s npm_verified=%s coverage=%s wordpress_verified=%s wordpress_terms=%s downloads_rows=%s ph_entries=%s ph_candidates=%s" % (
    s1["sources"], s1["npm_search_total"], s1["npm_verified"], s1["npm_coverage"],
    s1["wordpress_verified"], s1["wordpress_search_total"], s1["downloads_rows"],
    s1["ph_entries"], s1["ph_candidates"]))
print("ok - period2 changes new=%r updated=%r exited=%r" % (p2new, p2upd, p2exit))
print("digest=%s" % s1["replay_digest"][:12])
print("verified=%s" % s1["npm_verified"])
print("coverage=%s" % s1["npm_coverage"])
print("period2_new=%d/%d/%d" % (p2new["npm"], p2new["wordpress"], p2new["ph"]))
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
VERIFIED="$(grep '^verified=' "$REPLAY_OUT" | tail -1 | sed 's/^verified=//')"
COVERAGE="$(grep '^coverage=' "$REPLAY_OUT" | tail -1 | sed 's/^coverage=//')"
PERIOD2_NEW="$(grep '^period2_new=' "$REPLAY_OUT" | tail -1 | sed 's/^period2_new=//')"
SOURCES="$(grep '^ok - supply replay ' "$REPLAY_OUT" | sed -E 's/.* sources=([0-9]+) .*/\1/' | tail -1)"
if [ -z "$DIGEST_SHORT" ] || [ -z "$VERIFIED" ] || [ -z "$COVERAGE" ] || [ -z "$PERIOD2_NEW" ] || [ -z "$SOURCES" ]; then
  echo "taste-supply-failed reason=digest" >&2
  exit 1
fi

echo "taste-supply-ok tests=$TESTS_COUNT sources=$SOURCES verified=$VERIFIED coverage=$COVERAGE period2_new=$PERIOD2_NEW digest=$DIGEST_SHORT"
