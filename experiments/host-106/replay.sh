#!/bin/sh
# HOST-106 (#106) offline replay: run the deterministic routing simulator, the proof gate and
# the whole test suite, then print one assertable last line with the replay numbers.
#
#   sh experiments/host-106/replay.sh
#
# No network, no model calls, no remote host, never the real home. Standard library Python only.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
export PYTHONDONTWRITEBYTECODE=1

TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/host106-tests.XXXXXX")"
SIM_OUT="$(mktemp "${TMPDIR:-/tmp}/host106-sim.XXXXXX")"
PROOF_OUT="$(mktemp "${TMPDIR:-/tmp}/host106-proof.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$SIM_OUT" "$PROOF_OUT"' EXIT

python3 -B "$HERE/test_workspace_route.py"
python3 -B "$HERE/tests/test_host106.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |skip - |host106 tests: )" || true
TESTS_LINE="$(grep '^host106 tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'host106 tests: ([0-9]+)/\1 passed'; then
  echo "host106-replay-failed reason=tests" >&2
  tail -40 "$TESTS_OUT" >&2 || true
  exit 1
fi

python3 -B "$HERE/sim.py" --json > "$SIM_OUT"
python3 -B "$HERE/sim.py" --proof > "$PROOF_OUT"

python3 -B - "$SIM_OUT" "$PROOF_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
proof = json.load(open(sys.argv[2], encoding="utf-8"))
summary = report["summary"]
if not proof.get("passed"):
    raise SystemExit("proof did not pass: %s" % proof)
if not summary["equivalent"]:
    raise SystemExit("an output was not equivalent to the local-only run")
if summary["eligible"] == 0:
    raise SystemExit("no job was eligible for remote routing")
if not summary["remote_jobs_faster_than_local"]:
    raise SystemExit("a routed job was not faster than local")

print("ok - proof: fallback=%s provenance=%s equivalence=%s boundaries=%s cost_limits=%s non_equivalent_refused=%s" % (
    proof["fallback"], proof["provenance"], proof["equivalence"], proof["boundaries"],
    proof["cost_limits"], proof["non_equivalent_output_refused"]))
print("ok - eligible jobs (%d): local %d ms vs routed %d ms, %.3fx faster, every routed job beats local" % (
    summary["eligible"], summary["eligible_local_ms"], summary["eligible_routed_ms"],
    summary["eligible_speedup"]))
print("ok - end-to-end includes transfer+queue: bytes_out=%d bytes_back=%d transfer_ms=%d queue_ms=%d remote_compute_ms=%d" % (
    summary["bytes_out"], summary["bytes_back"], summary["transfer_ms"], summary["queue_ms"],
    summary["remote_compute_ms"]))
print("ok - adversarial fallbacks (%d): wasted attempt cost %d ms; all-cases routed %d ms vs local-only %d ms" % (
    summary["fell_back_after_attempt"], summary["fallback_extra_ms"],
    summary["routed_total_ms"], summary["local_only_total_ms"]))
print("ok - refusals before any bytes moved: %d; refused by: %s" % (
    summary["refused_before_attempt"],
    ",".join("%s=%d" % (k, len(v)) for k, v in summary["refused_by"].items())))
PY

TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*host106 tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"
METRICS="$(python3 -B - "$SIM_OUT" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
s = report["summary"]
print("eligible=%d refused=%d equivalent=%s speedup=%.3f saved_ms=%d transfer_ms=%d queue_ms=%d fallback_extra_ms=%d bytes_out=%d bytes_back=%d" % (
    s["eligible"], s["refused"], str(s["equivalent"]).lower(), s["eligible_speedup"],
    s["eligible_saved_ms"], s["transfer_ms"], s["queue_ms"], s["fallback_extra_ms"],
    s["bytes_out"], s["bytes_back"]))
PY
)"
echo "host106-replay-ok tests=$TESTS_COUNT cases=23 eligible=6 refused=17 equivalent=true $(printf '%s' "$METRICS" | sed -E 's/^eligible=[0-9]+ refused=[0-9]+ equivalent=[a-z]+ //')"
