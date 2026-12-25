#!/bin/sh
# Taste RSI T06 (#146) offline replay: run the whole render test suite (offline: no browser, no
# network, no model calls), recompute the p1/p2 report twice from the synthetic fixture corpus
# and recorded render descriptors, assert both runs give the same run digest and committed files,
# and print one assertable last line.
#
#   sh experiments/taste/render/replay.sh
#
# No network, no model calls, no money, no wall clock, no browser, never the real ~/.harness.
# Prints: taste-render-ok tests=N/N pages=<p1 rendered_ok> works=<p1 works> full=<pooled works full>
#         partial=<...> modal=<...> css_only=<...> unnamed_clusters=<named-null clusters> bias=<flag>
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
TESTS_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-render-tests.XXXXXX")"
REPLAY_OUT="$(mktemp "${TMPDIR:-/tmp}/taste-render-replay.XXXXXX")"
trap 'rm -f "$TESTS_OUT" "$REPLAY_OUT"' EXIT

PYTHONDONTWRITEBYTECODE=1 python3 -B "$HERE/tests/test_render.py" 2>&1 | tee "$TESTS_OUT" | grep -E "^(ok - |not ok - |taste render tests: )" || true
TESTS_LINE="$(grep '^taste render tests: ' "$TESTS_OUT" | tail -1 || true)"
if [ -z "$TESTS_LINE" ] || ! printf '%s' "$TESTS_LINE" | grep -qE 'taste render tests: ([0-9]+)/\1 passed'; then
  echo "taste-render-failed reason=tests" >&2
  exit 1
fi
TESTS_COUNT="$(printf '%s' "$TESTS_LINE" | sed -E 's/.*taste render tests: ([0-9]+)\/([0-9]+) passed/\1\/\2/')"

# Recompute the full report twice into scratch directories: identical bytes, identical to committed results/.
PYTHONDONTWRITEBYTECODE=1 python3 -B - "$HERE" "$TESTS_COUNT" >"$REPLAY_OUT" 2>&1 <<'PY' || { cat "$REPLAY_OUT" >&2; echo "taste-render-failed reason=replay" >&2; exit 1; }
import hashlib
import json
import os
import subprocess
import sys
import tempfile

here = sys.argv[1]
tests_count = sys.argv[2]
render = os.path.join(here, "render.py")
env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")

def snapshot_dir(directory):
    out = {}
    for name in sorted(os.listdir(directory)):
        path = os.path.join(directory, name)
        if os.path.isfile(path) and name.endswith(".json"):
            out[name] = hashlib.sha256(open(path, "rb").read()).hexdigest()
    return out

dirs = []
for _ in range(2):
    tmp = tempfile.mkdtemp(prefix="t06-replay-")
    proc = subprocess.run([sys.executable, "-B", render, "report", "--out", tmp, "--markdown"], capture_output=True, text=True, env=env)
    if proc.returncode != 0:
        print("not ok - report exited %d: %s" % (proc.returncode, proc.stderr.strip() or proc.stdout.strip()))
        sys.exit(1)
    dirs.append(tmp)

a, b = snapshot_dir(dirs[0]), snapshot_dir(dirs[1])
if a != b:
    print("not ok - report files differ across two runs: %r vs %r" % (a, b))
    sys.exit(1)
committed = snapshot_dir(os.path.join(here, "results"))
if a != committed:
    diff = sorted(k for k in set(a) | set(committed) if a.get(k) != committed.get(k))
    print("not ok - recomputed report differs from committed results/: %r" % (diff,))
    sys.exit(1)

report = json.load(open(os.path.join(dirs[0], "report.json"), encoding="utf-8"))
plan = json.load(open(os.path.join(here, "sampling_plan.json"), encoding="utf-8"))
if report["plan_sha256"] != plan["plan_sha256"]:
    print("not ok - plan sha256 mismatch")
    sys.exit(1)
p1 = report["p1"]["summary"]
pooled_after = report["pooled_dedup"]["after"]
bias = report["pooled_bias"]
clusters = report["clusters"]["clusters"]
if p1["rendered_ok"] != 25 or p1["works"] != 21 or p1["failures"] != 2 or p1["unauthorized_skipped"] != 1:
    print("not ok - unexpected p1 summary %r" % (p1,))
    sys.exit(1)
if report["pooled_dedup"]["before"]["total"] != 36 or pooled_after["total"] != 26:
    print("not ok - unexpected pooled dedup %r" % (report["pooled_dedup"],))
    sys.exit(1)
if bias["flag"] != "biased_upward":
    print("not ok - trigger bias flag is %r" % (bias["flag"],))
    sys.exit(1)
if report["clusters"]["growing_clusters"] != ["C-unnamed-4"]:
    print("not ok - unexpected growing clusters %r" % (report["clusters"]["growing_clusters"],))
    sys.exit(1)
unnamed = 0
for cluster in clusters:
    if cluster["name"] is not None or cluster["named_by"] is not None or cluster["status"] != "pending_human_review":
        print("not ok - automated run named a cluster: %r" % (cluster,))
        sys.exit(1)
    unnamed += 1
cost = report["pooled_cost"]
if cost["model_calls"] != 0 or cost["tokens"] != 0 or cost["cost_usd"] != 0.0 or cost["render_calls"] != 38:
    print("not ok - unexpected cost %r" % (cost.get("totals"),))
    sys.exit(1)
print("ok - render report p1 pages=%d works=%d failures=%d unauthorized=%d" % (
    p1["rendered_ok"], p1["works"], p1["failures"], p1["unauthorized_skipped"]))
print("ok - dedup before=%d after=%d collapsed=%d" % (
    report["pooled_dedup"]["before"]["total"], pooled_after["total"], report["pooled_dedup"]["collapsed_pages"]))
print("ok - trigger bias triggered=%.4f random=%.4f bias=%.4f ci=[%.4f,%.4f] flag=%s" % (
    bias["triggered"]["glass_rate"], bias["random_control"]["glass_rate"], bias["bias"],
    bias["bias_ci"][0], bias["bias_ci"][1], bias["flag"]))
print("ok - growing cluster C-unnamed-4 name=null status=pending_human_review unnamed=%d" % unnamed)
print("ok - cost model_calls=0 tokens=0 usd=0 render_calls=%d ms=%d works=%d" % (
    cost["render_calls"], cost["totals"]["render_ms"], cost["totals"]["deduped_works"]))
print("digest=%s" % report["run_digest"][:12])
print("taste-render-ok tests=%s pages=%d works=%d full=%d partial=%d modal=%d css_only=%d unnamed_clusters=%d bias=%s" % (
    tests_count, p1["rendered_ok"], p1["works"],
    pooled_after["full_page_glass"]["count"], pooled_after["partial_glass"]["count"],
    pooled_after["modal_local_glass"]["count"], pooled_after["css_only_not_rendered"]["count"],
    unnamed, bias["flag"]))
PY

cat "$REPLAY_OUT"
