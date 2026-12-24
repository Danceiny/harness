#!/bin/sh
# Taste RSI T03 (#143) offline replay: run the whole collector test suite (fake fetcher, fake
# clock, fake sleep; zero network) and replay the committed demo state twice, asserting the same
# digest and zero network calls. Prints one assertable last line.
#
#   sh experiments/taste/collector/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-collector-ok tests=N/N requests=<demo ledger requests> digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-collector-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-collector-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_collector.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste collector tests: )" || true
TESTS_LINE="$(grep '^taste collector tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste collector tests: ([0-9]+)/\1 passed'; then
  echo "taste-collector-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste collector tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Offline replay of the committed demo state twice: same digest, zero network, all invariants.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-collector-failed reason=replay" >&2; exit 1; }
import json
import os
import sys

here = sys.argv[1]
sys.path.insert(0, here)
import collect

demo = here + "/demo"
registry = collect.load_registry(demo + "/registry.json")
state = demo + "/state"
runs = []
for _ in range(2):
    runs.append(collect.replay_state(registry=registry, state_dir=state, cadence="daily",
                                     now="2026-12-26T10:05:51Z"))
if runs[0]["report_digest"] != runs[1]["report_digest"]:
    print("not ok - replay digest changed across two replays")
    sys.exit(1)
report = runs[0]
if report["budget"]["network_calls"] != 0:
    print("not ok - replay reported network calls")
    sys.exit(1)
if not all(report["invariants"].values()):
    print("not ok - invariants failed: %r" % (report["invariants"],))
    sys.exit(1)
if report["counts"] != {"ok": 3}:
    print("not ok - unexpected demo counts %r" % (report["counts"],))
    sys.exit(1)
if report["budget"]["ledger_requests"] != 3:
    print("not ok - expected 3 demo ledger requests, got %r" % (report["budget"]["ledger_requests"],))
    sys.exit(1)
statuses = sorted(u["status"] for u in report["units"])
if statuses != ["ok", "ok", "ok"]:
    print("not ok - unexpected unit statuses %r" % (statuses,))
    sys.exit(1)
if not any(u.get("recovered") for u in report["units"]):
    print("not ok - demo is missing the recovered (interrupted recovery) unit")
    sys.exit(1)
values = sorted(u["value"]["total_count"] for u in report["units"])
print("ok - demo replay counts=%r requests=%d bytes=%d recovered=1 values=%r" % (
    report["counts"], report["budget"]["ledger_requests"], report["budget"]["ledger_bytes"], values))
print("digest=%s" % report["report_digest"][:12])
print("requests=%d" % report["budget"]["ledger_requests"])
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
REQUESTS="$(grep '^requests=' "$REPLAY_OUT" | tail -1 | sed 's/^requests=//')"
if [ -z "$DIGEST_SHORT" ] || [ -z "$REQUESTS" ]; then
  echo "taste-collector-failed reason=digest" >&2
  exit 1
fi

echo "taste-collector-ok tests=$TESTS_COUNT requests=$REQUESTS digest=$DIGEST_SHORT"
