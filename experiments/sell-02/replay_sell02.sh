#!/bin/sh
# SELL-02 replay (issue #33): regenerate the source bindings in a scratch directory, check they
# are byte-identical to the committed inputs/sources.json, validate the four versioned inputs,
# recompute the report and check it is byte-identical to the committed results, and run the
# 23 tests. Offline only: no network, no publishing, no customer contact, no telemetry;
# nothing touches the real ~/.harness (the scripts read only the files named on the command
# line).
#
# Usage:
#   sh experiments/sell-02/replay_sell02.sh [--out DIR]
#
# --out    scratch directory (default: a mktemp directory); committed files are never modified
#
# Exit 0 when the sources regenerate identically, validation passes, the report recomputes
# identically and every test passes; 1 otherwise.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    *) echo "replay_sell02: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ -z "$OUT" ]; then OUT="$(mktemp -d "${TMPDIR:-/tmp}/sell02-replay.XXXXXX")"; fi
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"

echo "# SELL-02 replay (synthetic data only; no publishing, no customer contact, no telemetry)"
echo "out=$OUT"

# 1. regenerate the source bindings and require them byte-identical to the committed file
python3 "$HERE/build_sources.py" --out "$OUT/sources.json" >/dev/null
if ! cmp -s "$OUT/sources.json" "$HERE/inputs/sources.json"; then
  echo "replay_sell02: regenerated sources.json differs from the committed inputs/sources.json" >&2
  exit 1
fi
echo "step=sources_regenerated identical=yes"

# 2. validate the four versioned inputs against the upstream files
python3 "$HERE/sell02.py" validate --inputs "$HERE/inputs" > "$OUT/validation.json"
python3 - "$OUT/validation.json" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
assert doc["ok"] is True and not doc["problems"], doc
print("step=validate ok=yes facts=%d checks=%d" % (doc["facts"], len(doc["checks"])))
PY

# 3. recompute the report in the scratch directory and require it byte-identical to the committed one
python3 "$HERE/sell02.py" report --inputs "$HERE/inputs" --out "$OUT/report.json" --md "$OUT/report.md" > "$OUT/report.line"
for name in report.json report.md; do
  if ! cmp -s "$OUT/$name" "$HERE/results/$name"; then
    echo "replay_sell02: regenerated $name differs from the committed results/$name" >&2
    exit 1
  fi
done
echo "step=report identical=yes $(cat "$OUT/report.line")"

# 4. the tests (each runs on temporary copies; the committed inputs are only read)
python3 "$HERE/test_sell02.py" > "$OUT/tests.log"
tail -1 "$OUT/tests.log"

# 5. the assertable last line
SUMMARY="$(cat "$OUT/report.line")"
echo "sell02-replay-ok $SUMMARY out=$OUT"
