#!/bin/sh
# RSI-007 real comparison: direct proposal vs Gear ACE on the same batch, model and budgets.
#
# Costs real model money and takes ~30-35 minutes (3 baseline task attempts, 1 direct proposal
# call + 3 task attempts, 2 ACE meta calls + 6 task attempts). Needs:
#   - a built harness binary (cd rust && cargo build --locked --bin harness)
#   - claude CLI with a model proxy configured (ANTHROPIC_BASE_URL / ANTHROPIC_AUTH_TOKEN)
#   - the pinned Gear 0.2.5 package on PYTHONPATH (sh adapter/install_gear.sh DEST)
#   - a warm cargo target directory (WARM_TARGET / CARGO_HOME_DIR point at a tree already built
#     once with `cargo build --offline --locked --bin harness`, or leave unset for a cold build)
#
# Usage: sh experiments/rsi-007/run_real.sh [OUT_DIR]
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
OUT=${1:-/tmp/rsi007-real}
BIN=${HARNESS_BIN:-$REPO/target/debug/harness}
CLAUDE=${CLAUDE_BIN:-$(command -v claude || echo claude)}
MODEL=${RSI007_MODEL:-ccs-claude-openai--deepseek-v4.1-flash-1214[1m]}
GEAR_PY=${GEAR_PYTHONPATH:-/tmp/rsi007-gear-pin/gear/python}
BATCH="$HERE/batch.json"
SHARED="$OUT/shared"
if [ ! -x "$BIN" ]; then
  echo "harness binary not found at $BIN — build it first: (cd rust && cargo build --locked --bin harness)" >&2
  exit 1
fi
if [ ! -d "$GEAR_PY/gear" ]; then
  echo "pinned Gear not found at $GEAR_PY — run: sh $HERE/adapter/install_gear.sh /tmp/rsi007-gear-pin" >&2
  exit 1
fi
rm -rf "$OUT"
mkdir -p "$SHARED/harness" "$SHARED/user"
COMMON="--harness $BIN --harness-home $SHARED/harness --user-home $SHARED/user --repo $REPO --batch $BATCH --claude $CLAUDE --model $MODEL --budget 0.80 --meta-budget 0.10 --max-turns 40 --timeout-s 480 --parallel 3"
if [ -n "${WARM_TARGET:-}" ]; then
  COMMON="$COMMON --warm-target $WARM_TARGET --cargo-home ${CARGO_HOME_DIR:-$HOME/.cargo/registry}"
fi
export PYTHONPATH="$GEAR_PY"
python3 "$HERE/adapter/gear_ace_adapter.py" --mode real --baseline-only --out "$OUT/baseline" $COMMON --label rsi007-real
python3 "$HERE/adapter/direct_proposal.py" --out "$OUT/direct" $COMMON --baseline-report "$OUT/baseline/report.json" --eval-mode real
python3 "$HERE/adapter/gear_ace_adapter.py" --mode real --out "$OUT/ace" $COMMON --baseline-report "$OUT/baseline/report.json" --rounds 2 --gear-python-root "$GEAR_PY" --label rsi007-real-ace
python3 "$HERE/adapter/compare.py" --baseline-report "$OUT/baseline/report.json" --direct-report "$OUT/direct/report.json" --ace-report "$OUT/ace/report.json" --out "$OUT"
echo "real comparison written to $OUT/comparison.md"
echo "commit a sanitized copy with: python3 $HERE/adapter/collect_results.py --run $OUT --dest $HERE/results/real --repo $REPO"
