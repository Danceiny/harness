#!/bin/sh
# Taste RSI T01 (#141) offline replay: run the whole test suite, replay the public synthetic
# snapshot twice (asserting the same digest), and print one assertable last line.
#
#   sh experiments/taste/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-replay-ok tests=N/N digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_taste.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste tests: )" || true
TESTS_LINE="$(grep '^taste tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste tests: ([0-9]+)/\1 passed'; then
  echo "taste-replay-failed reason=tests" >&2
  exit 1
fi

PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-replay-failed reason=replay" >&2; exit 1; }
import json
import subprocess
import sys

here = sys.argv[1]
taste = here + "/taste.py"
public = here + "/samples/public"

runs = []
for _ in range(2):
    proc = subprocess.run(
        [sys.executable, "-B", taste, "replay", public, "--json"],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        print("not ok - replay exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    runs.append(json.loads(proc.stdout))

if runs[0]["digest"] != runs[1]["digest"]:
    print("not ok - digest changed across two replays: %s vs %s" % (runs[0]["digest"], runs[1]["digest"]))
    sys.exit(1)
report = runs[0]
if not report.get("split_ok"):
    print("not ok - split check did not pass")
    sys.exit(1)
if report["protocol_sha256"] != json.load(open(here + "/protocol.json", encoding="utf-8"))["protocol_sha256"]:
    print("not ok - protocol hash mismatch")
    sys.exit(1)
if report["protocol_sha256"] != json.load(open(here + "/samples/public/snapshot.json", encoding="utf-8"))["protocol_sha256"]:
    print("not ok - snapshot protocol hash mismatch")
    sys.exit(1)
agg = report["aggregates"]["glassmorphism|share_of_page_loads"]
if agg["count"] != 3 or agg["median"] != 27.0:
    print("not ok - unexpected aggregate %r" % (agg,))
    sys.exit(1)
print("ok - replay digest=%s split_ok=true records=%d/%d/%d/%d" % (
    report["digest"],
    report["records"]["style"], report["records"]["source"],
    report["records"]["observation"], report["records"]["comparison"],
))

# Broken snapshots must be refused with the named error code.
expected = {
    "cross-split-work": "cross_split_work",
    "cross-split-time": "cross_split_time",
    "mixed-units": "mixed_units",
    "future-collected": "future_record",
    "private-data": "private_data_in_public",
    "unknown-reference": "unknown_reference",
}
for name, code in sorted(expected.items()):
    proc = subprocess.run(
        [sys.executable, "-B", taste, "snapshot", here + "/samples/broken/snapshots/" + name],
        capture_output=True, text=True,
    )
    if proc.returncode == 0 or code not in proc.stdout:
        print("not ok - broken snapshot %s should be refused with %s: %s" % (name, code, proc.stdout.strip()))
        sys.exit(1)
    print("ok - refused %s with %s" % (name, code))

# Empty sample and unknown values replay to an explicit unknown, never 0.
for name in ("empty-sample", "unknown-value"):
    proc = subprocess.run(
        [sys.executable, "-B", taste, "replay", here + "/samples/broken/snapshots/" + name],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        print("not ok - %s replay exited %d: %s" % (name, proc.returncode, proc.stderr.strip()))
        sys.exit(1)
    doc = json.loads(proc.stdout)
    if "unknown" not in doc["result"]:
        print("not ok - %s result is not unknown: %r" % (name, doc.get("result")))
        sys.exit(1)
    print("ok - %s result=%s" % (name, doc["result"]["unknown"]))

print("digest=%s" % report["digest"][:12])
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
if [ -z "$DIGEST_SHORT" ]; then
  echo "taste-replay-failed reason=digest" >&2
  exit 1
fi

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
echo "taste-replay-ok tests=$TESTS_COUNT digest=$DIGEST_SHORT"
