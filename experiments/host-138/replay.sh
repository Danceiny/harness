#!/bin/sh
# HOST-138 (#138) replay: run the direct / fixed / adaptive comparison with the real binary
# (3 balanced rounds by default, or ROUNDS=12 for the full measurement) in a temporary directory,
# and assert that every agent and mode produced the same output. No network, never the real home.
#
#   sh experiments/host-138/replay.sh
#   ROUNDS=12 sh experiments/host-138/replay.sh
#   HARNESS_BIN=/path/to/harness sh experiments/host-138/replay.sh
#
# Prints one assertable last line:
#   host-138-replay-ok agents=4 packages=2 rounds=3 modes=baseline,fixed,adaptive sha=<short> adaptive_wins=<n>/3
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
REPO="$(cd "$HERE/../.." && pwd -P)"
BIN="${HARNESS_BIN:-$REPO/target/debug/harness}"
ROUNDS="${ROUNDS:-3}"
AGENTS="${AGENTS:-4}"
PACKAGES="${PACKAGES:-2}"
if [ ! -x "$BIN" ]; then
  if command -v cargo >/dev/null 2>&1; then
    (cd "$REPO/rust" && cargo build --locked --offline --bin harness >/dev/null 2>&1) || true
  fi
fi
if [ ! -x "$BIN" ]; then
  echo "host-138-replay-failed reason=no-binary bin=$BIN" >&2
  exit 1
fi

# The benchmark itself raises when agents differ or output changes between modes; this wrapper
# repeats the hash and mode checks from the printed rows so the last line is independent evidence.
if ! python3 -B "$HERE/tests/check_results.py" >/dev/null; then
  echo "host-138-replay-failed reason=committed-results" >&2
  python3 -B "$HERE/tests/check_results.py" >&2 || true
  exit 1
fi

OUT="$(mktemp "${TMPDIR:-/tmp}/host138-replay.XXXXXX")"
trap 'rm -f "$OUT"' EXIT
python3 -B "$REPO/scripts/resource-bench.py" "$BIN" --agents "$AGENTS" --packages "$PACKAGES" \
  --rounds "$ROUNDS" --compare-adaptive > "$OUT"

python3 - "$OUT" "$AGENTS" "$PACKAGES" "$ROUNDS" <<'PY'
import json
import sys

path, agents, packages, rounds = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
lines = [json.loads(line) for line in open(path, encoding="utf-8") if line.strip()]
rows = [row for row in lines if "mode" in row]
summary = lines[-1]
modes = ("baseline", "fixed", "adaptive")
if len(rows) != rounds * len(modes):
    raise SystemExit("unexpected row count: %d for %d rounds" % (len(rows), rounds))
if sorted({row["mode"] for row in rows}) != sorted(modes):
    raise SystemExit("missing a mode")
if len({row["sha256"] for row in rows}) != 1 or rows[0]["sha256"] != summary["sha256"]:
    raise SystemExit("output hash differs across agents or modes")
by_round = {}
for row in rows:
    if row["round"] not in by_round:
        assert sorted(r["mode"] for r in rows if r["round"] == row["round"]) == sorted(modes)
    by_round.setdefault(row["round"], {})[row["mode"]] = row
wins = sum(1 for r in by_round.values() if r["adaptive"]["seconds"] < r["fixed"]["seconds"])
values = summary["modes"]
print("ok - direct %.3fs fixed %.3fs adaptive %.3fs; sha256 %s identical across %d agents and %d modes" % (
    values["baseline"]["median_s"], values["fixed"]["median_s"], values["adaptive"]["median_s"],
    summary["sha256"][:16], agents, len(modes)))
print("ok - adaptive workers_per_build=1 slot_limits=%s" % sorted({
    tuple(r["slot_limits"]) for r in rows if r["mode"] == "adaptive"}))
print("host-138-replay-ok agents=%d packages=%d rounds=%d modes=%s sha=%s adaptive_wins=%d/%d" % (
    agents, packages, rounds, ",".join(modes), summary["sha256"][:8], wins, rounds))
PY
