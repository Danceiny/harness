#!/bin/sh
# REC-02 (#420) offline replay: decide every sample, run the whole test suite, and print one
# assertable last line. It reads only and writes no file: no network, no model calls, no money,
# never the real ~/.harness, no state of its own.
#
#   sh experiments/rec-02/replay.sh
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PY="${PYTHON:-python3}"

if ! TESTS_OUT="$("$PY" -B "$HERE/tests/test_rec02.py")"; then
  printf '%s\n' "$TESTS_OUT"
  echo "rec02-replay-failed reason=tests" >&2
  exit 1
fi
printf '%s\n' "$TESTS_OUT" | grep -E '^(ok - |not ok - )' || true
TESTS_LINE="$(printf '%s\n' "$TESTS_OUT" | grep '^rec02 tests: ' || true)"
passed="$(printf '%s' "$TESTS_LINE" | sed -n 's/^rec02 tests: \([0-9]*\)\/\([0-9]*\) passed$/\1/p')"
total="$(printf '%s' "$TESTS_LINE" | sed -n 's/^rec02 tests: \([0-9]*\)\/\([0-9]*\) passed$/\2/p')"
if [ -z "$passed" ] || [ "$passed" != "$total" ]; then
  echo "rec02-replay-failed reason=tests" >&2
  exit 1
fi

samples=0
decided=0
refused=0
for file in "$HERE"/samples/*; do
  name="$(basename "$file")"
  samples=$((samples + 1))
  if line="$("$PY" -B "$HERE/decide.py" "$file" 2>/dev/null)"; then
    decided=$((decided + 1))
    summary="$(printf '%s' "$line" | "$PY" -B -c 'import json, sys
d = json.load(sys.stdin)
print("decided rounds=%d gaps=%d hints=%d" % (d["rounds"], len(d["gaps"]), len(d["hints"])))')"
  else
    refused=$((refused + 1))
    summary="$(printf '%s' "$line" | "$PY" -B -c 'import json, sys
d = json.load(sys.stdin)
print("refused reason=%s%s" % (d["reason"], " order=" + d["order"] if "order" in d else ""))')"
  fi
  echo "ok - $name $summary"
done

real="$(printf '%s' "$("$PY" -B "$HERE/decide.py" "$HERE/samples/real-harness-history.json")" \
  | "$PY" -B -c 'import json, sys
d = json.load(sys.stdin)
sample = json.load(open(sys.argv[1], encoding="utf-8"))
items = sample["provenance"]["gap_items"]
pairs = sum(max(row["rounds"] - 1, 0) for row in d["gaps"])
hints = len(d["hints"])
between = sample["provenance"]["counts"]["pairs_with_a_record_between"]
share = "%.1f" % (100.0 * hints / pairs) if pairs else "0.0"
by_item = {}
for row in d["gaps"]:
    entry = by_item.setdefault(items.get(row["gap"], "other"), [0, 0])
    entry[0] += sum(1 for hint in d["hints"] if hint["gap"] == row["gap"])
    entry[1] += max(row["rounds"] - 1, 0)
print("by_item=" + " ".join("%s:%d/%d" % (item, by_item[item][0], by_item[item][1])
      for item in sorted(by_item, key=lambda name: (-by_item[name][0], name)) if by_item[item][0]))
print("real_gaps=%d real_rounds=%d real_pairs=%d real_no_new_pairs=%d "
      "real_pairs_with_a_record_between=%d real_share=%s"
      % (len(d["gaps"]), d["rounds"], pairs, hints, between, share))
' "$HERE/samples/real-harness-history.json")"
by_item="$(printf '%s\n' "$real" | sed -n 's/^by_item=//p')"
real="$(printf '%s\n' "$real" | sed -n '/^real_gaps=/p')"
echo "ok - real-history by item (pairs without new evidence / adjacent pairs): $by_item"
# The measurement of the real sample is recorded: a change in the sample or in the rule that
# moves it is a finding, not a new number to print.
case "$real" in
  "real_gaps=105 real_rounds=218 real_pairs=113 real_no_new_pairs=97 real_pairs_with_a_record_between=16 real_share=85.8") ;;
  *)
    echo "rec02-replay-failed reason=real-history measured: $real" >&2
    exit 1
    ;;
esac

echo "rec02-replay-ok samples=$samples decided=$decided refused=$refused tests=$passed/$total $real"
