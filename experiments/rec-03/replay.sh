#!/bin/sh
# REC-03 (#421) offline replay: run the delivery-stage test suite, replay every synthetic stream,
# and print one assertable last line. Everything is deterministic, offline and synthetic: no
# network, no clock, no real home, no product code, and nothing under this directory is written.
#
#   sh experiments/rec-03/replay.sh
#
# The last line is
#   rec03-replay-ok tests=N/N streams=K recommend=A incomplete=B refused=C expected_held=true
#   rollback_ok=true history_ok=true idempotent=true readonly=true
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/rec03-tests.XXXXXX")"
JSON_OUT="$(mktemp "${TMPDIR:-/tmp}/rec03-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$JSON_OUT"' EXIT

python3 -B "$HERE/tests/test_rec03.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |rec03 tests: )" || true
TESTS_LINE="$(grep '^rec03 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'rec03 tests: ([0-9]+)/\1 passed'; then
  echo "rec03-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*rec03 tests: ([0-9]+)\/([0-9]+) passed.*/\1\/\2/')"

# The committed results are read, never rewritten: a checksum on both sides of the replay.
BEFORE="$(cksum "$HERE/results/replay.json")"
python3 -B "$HERE/replay.py" --json > "$JSON_OUT"
AFTER="$(cksum "$HERE/results/replay.json")"

FINAL="$(python3 - "$JSON_OUT" "$TESTS_COUNT" "$BEFORE" "$AFTER" <<'PY'
import json
import sys

summary = json.load(open(sys.argv[1], encoding="utf-8"))
tests, before, after = sys.argv[2], sys.argv[3], sys.argv[4]
problems = []
if before != after:
    problems.append("the replay rewrote results/replay.json")
for key in ("expected_held", "rollback_ok", "history_ok", "idempotent"):
    if not summary.get(key):
        problems.append("%s is false" % key)
if summary["streams"] != summary["recommend"] + summary["incomplete"] + summary["refused"]:
    problems.append("the stream counts do not add up")
if summary["recommend"] < 1 or summary["incomplete"] < 1 or summary["refused"] < 1:
    problems.append("the streams do not cover all three decisions")
if problems:
    for problem in problems:
        print("not ok - %s" % problem)
    sys.exit(1)
print("ok - %d streams: %d recommend completion, %d incomplete, %d refused" % (
    summary["streams"], summary["recommend"], summary["incomplete"], summary["refused"]))
print("ok - rollback clears all five stages and the audit keeps every event; a re-delivered "
      "event moves no verdict; the committed results were read, not rewritten")
print("rec03-replay-ok tests=%s streams=%d recommend=%d incomplete=%d refused=%d "
      "expected_held=%s rollback_ok=%s history_ok=%s idempotent=%s readonly=%s" % (
          tests, summary["streams"], summary["recommend"], summary["incomplete"], summary["refused"],
          "true" if summary["expected_held"] else "false",
          "true" if summary["rollback_ok"] else "false",
          "true" if summary["history_ok"] else "false",
          "true" if summary["idempotent"] else "false",
          "true" if before == after else "false"))
PY
)" || {
  echo "rec03-replay-failed reason=assertions" >&2
  exit 1
}

printf '%s\n' "$FINAL"
