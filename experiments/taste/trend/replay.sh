#!/bin/sh
# Taste RSI T07 (#147) offline replay: run the whole trend test suite, run the glassmorphism and
# liquid-glass replays from the locked T02/T05 snapshots twice (asserting identical judgment
# digests), and print one assertable last line.
#
#   sh experiments/taste/trend/replay.sh
#
# No network, no model calls, no money, no wall clock, never the real ~/.harness.
# Prints: taste-trend-ok tests=N/N cases=K glassmorphism_stage=<stage> fatigue=<unknown> growth=<call> digest=<short sha>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-trend-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-trend-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_trend.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste trend tests: )" || true
TESTS_LINE="$(grep '^taste trend tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste trend tests: ([0-9]+)/\1 passed'; then
  echo "taste-trend-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste trend tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Replay twice; both runs must print the same judgment digest and the assertable last line.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-trend-failed reason=replay" >&2; exit 1; }
import json
import subprocess
import sys

here = sys.argv[1]
replay = here + "/replay.py"
now = "2026-12-24T12:00:00Z"

runs = []
for _ in range(2):
    proc = subprocess.run([sys.executable, "-B", replay, "--all", "--now", now, "--json"], capture_output=True, text=True)
    if proc.returncode != 0:
        print("not ok - replay exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    runs.append(json.loads(proc.stdout))

g0, g1 = runs[0]["glassmorphism"], runs[1]["glassmorphism"]
if g0["judgment"]["judgment_digest"] != g1["judgment"]["judgment_digest"]:
    print("not ok - judgment digest changed across two replays")
    sys.exit(1)
if not g0.get("ok") or g0.get("problems"):
    print("not ok - glassmorphism replay problems: %r" % (g0.get("problems"),))
    sys.exit(1)
if runs[0].get("network_calls") != 0 or runs[0].get("model_calls") != 0:
    print("not ok - replay touched network or model")
    sys.exit(1)
j = g0["judgment"]
if j["popularity_stage"]["value"] != "growing" or j["popularity_stage"]["detail"]["code"] != "technical_expansion":
    print("not ok - glassmorphism stage is not technical expansion: %r" % (j["popularity_stage"]["value"],))
    sys.exit(1)
if j["fatigue_risk"]["value"] != "unknown" or j["fatigue_risk"]["label_zh"] != "公众疲劳未知":
    print("not ok - glassmorphism fatigue is not 公众疲劳未知: %r" % (j["fatigue_risk"]["value"],))
    sys.exit(1)
if j["growth_call"]["value"] != "meaningful_growth":
    print("not ok - glassmorphism growth_call is not meaningful_growth: %r" % (j["growth_call"]["value"],))
    sys.exit(1)
for d in ("demand", "recognition", "exposure", "differentiation"):
    cell = j["dimensions"][d]
    if cell["status"] != "unknown" or "unknown" not in cell["value"]:
        print("not ok - cell %s must be unknown with a reason: %r" % (d, cell["status"]))
        sys.exit(1)
base = g0["baseline"]
print("ok - glassmorphism stage=%s(%s) fatigue=%s growth=%s digest=%s" % (
    j["popularity_stage"]["value"], j["popularity_stage"]["detail"]["code"],
    j["fatigue_risk"]["value"], j["growth_call"]["value"], j["judgment_digest"][:12]))
print("ok - chrome=%s github=%s" % (
    ",".join("%s:%.2f" % (y, base["chrome_baseline"][y]) for y in sorted(base["chrome_baseline"])),
    ",".join("%s:%d" % (y, base["github_baseline"][y]) for y in sorted(base["github_baseline"]))))
print("ok - deltas chrome=%s github=%s" % (
    ",".join("%s:%+.1f%%" % (k, v["relative_change_pct_1dp"]) for k, v in sorted(base["chrome_deltas"].items())),
    ",".join("%s:%+.1f%%" % (k, v["relative_change_pct_1dp"]) for k, v in sorted(base["github_deltas"].items()))))
lg = runs[0]["liquid_glass"]
if not lg.get("ok"):
    print("not ok - liquid-glass replay failed")
    sys.exit(1)
print("ok - liquid-glass separate style stage=%s fatigue=%s" % (
    lg["summary"]["popularity_stage"], lg["summary"]["fatigue_risk"]))
cases = 1
for name in ("high_frequency_classic", "over_adoption", "revival", "source_conflict", "stale",
             "single_source", "missing_demand", "empty_sample"):
    proc = subprocess.run([sys.executable, "-B", here + "/trend.py", "assess",
                           "--signals", here + "/samples/" + name + ".json", "--json"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        print("not ok - sample %s exited %d: %s" % (name, proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    judgment = json.loads(proc.stdout)
    expected = json.load(open(here + "/samples/" + name + ".json", encoding="utf-8"))["expected"]
    for field in ("popularity_stage", "fatigue_risk", "growth_call"):
        if expected.get(field) is not None and judgment[field]["value"] != expected[field]:
            print("not ok - sample %s %s=%r expected %r" % (name, field, judgment[field]["value"], expected[field]))
            sys.exit(1)
    cases += 1
    print("ok - sample %s stage=%s fatigue=%s growth=%s" % (
        name, judgment["popularity_stage"]["value"], judgment["fatigue_risk"]["value"], judgment["growth_call"]["value"]))
# lookahead must be refused with the named error
proc = subprocess.run([sys.executable, "-B", here + "/trend.py", "assess",
                       "--signals", here + "/samples/lookahead.json", "--json"],
                      capture_output=True, text=True)
if proc.returncode == 0 or "lookahead_refused" not in proc.stdout:
    print("not ok - lookahead sample was not refused with lookahead_refused")
    sys.exit(1)
cases += 1
print("ok - sample lookahead refused with lookahead_refused")
print("digest=%s" % j["judgment_digest"][:12])
print("cases=%d" % cases)
PY

cat "$REPLAY_OUT"
DIGEST_SHORT="$(grep '^digest=' "$REPLAY_OUT" | tail -1 | sed 's/^digest=//')"
CASES="$(grep '^cases=' "$REPLAY_OUT" | tail -1 | sed 's/^cases=//')"
if [ -z "$DIGEST_SHORT" ] || [ -z "$CASES" ]; then
  echo "taste-trend-failed reason=digest" >&2
  exit 1
fi

echo "taste-trend-ok tests=$TESTS_COUNT cases=$CASES glassmorphism_stage=growing fatigue=unknown growth=meaningful_growth digest=$DIGEST_SHORT"
