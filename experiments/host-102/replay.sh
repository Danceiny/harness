#!/bin/sh
# P1-1 (#102) offline replay: run the whole test suite, then the fake and (when pnpm 10.15.1 is
# on PATH) the real benchmark. No network, no model calls, never the real home or ~/.harness.
#
#   sh experiments/host-102/replay.sh
#
# Prints one assertable last line: `host102-replay-ok tests=N/N ...`.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/host102-tests.XXXXXX")"
trap 'rm -f "$TESTS_OUT"' EXIT

python3 "$HERE/tests/test_host102.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |test_|host102 tests: )" || true
TESTS_LINE="$(grep '^host102 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | python3 -c '
import re, sys
line = sys.stdin.read()
m = re.search(r"host102 tests: (\d+)/(\d+) passed(?:, (\d+) skipped)?", line)
sys.exit(0 if m and int(m.group(1)) + int(m.group(3) or 0) == int(m.group(2)) else 1)
'; then
  echo "host102-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi

python3 - "$HERE" <<'PY'
import json
import os
import subprocess
import sys

here = sys.argv[1]
bench = os.path.join(here, "bench.py")

def run(pnpm):
    proc = subprocess.run([sys.executable, bench, "--pnpm", pnpm, "--json"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        return None, proc.stderr.strip()[-300:]
    return json.loads(proc.stdout), None

fake, fake_err = run("fake")
if fake is None:
    print("not ok - bench fake: %s" % fake_err)
    sys.exit(1)
assert fake["evidence"] == "simulated", fake["evidence"]
assert fake["cold"]["payload"]["cache"] == "miss-published", fake["cold"]
assert fake["warm_new_checkout"]["payload"]["cache"] == "hit", fake["warm_new_checkout"]
assert fake["warm_same_checkout"]["payload"]["cache"] == "hit", fake["warm_same_checkout"]
assert fake["disk"]["unique_bytes"] > 0
assert fake["disk"]["per_path"]["checkout_1_node_modules"]["shared_bytes"] > 0
for key in ("cow_clone_duplication", "network_time", "real_registry_download"):
    assert fake["unknowns"][key] is None, (key, fake["unknowns"][key])
print("ok - bench fake (simulated): cold=%sms warm_new=%sms warm_same=%sms unique_bytes=%s" % (
    fake["cold"]["elapsed_ms"], fake["warm_new_checkout"]["elapsed_ms"],
    fake["warm_same_checkout"]["elapsed_ms"], fake["disk"]["unique_bytes"]))

real = None
try:
    version = subprocess.run(["pnpm", "--version"], capture_output=True, text=True)
    if version.returncode == 0 and version.stdout.strip() == "10.15.1":
        real, real_err = run("real")
        if real is None:
            print("not ok - bench real: %s" % real_err)
            sys.exit(1)
except OSError:
    real = None

if real is not None:
    assert real["evidence"] == "measured", real["evidence"]
    assert real["cold"]["payload"]["cache"] == "miss-published", real["cold"]
    assert real["warm_new_checkout"]["payload"]["cache"] == "hit", real["warm_new_checkout"]
    assert real["warm_same_checkout"]["payload"]["cache"] == "hit", real["warm_same_checkout"]
    assert real["disk"]["unique_bytes"] > 0
    print("ok - bench real (measured): cold=%sms warm_new=%sms warm_same=%sms unique_bytes=%s" % (
        real["cold"]["elapsed_ms"], real["warm_new_checkout"]["elapsed_ms"],
        real["warm_same_checkout"]["elapsed_ms"], real["disk"]["unique_bytes"]))
    mode = "measured"
else:
    print("skip - bench real: pnpm 10.15.1 is not on PATH (only the simulated arm ran)")
    mode = "simulated-only"
print("mode=%s" % mode)
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | python3 -c '
import re, sys
m = re.search(r"host102 tests: (\d+)/(\d+) passed(?:, (\d+) skipped)?", sys.stdin.read())
print("%s/%s%s" % (m.group(1), m.group(2), (" skip=" + m.group(3)) if m.group(3) else "") if m else "0/0")
')"
echo "host102-replay-ok tests=$TESTS_COUNT"
