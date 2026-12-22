#!/bin/sh
# Replay of the five manual operator steps used to submit the RSI-005 round 1 candidate.
#
# Round 1 measured candidate submission as the most human-expensive step: a person ran these five
# commands by hand. This script replays them one at a time, times each step and writes the operator
# log the loop reads. Round 2 replaces it with scripts/prepare_candidate.py (zero human steps).
#
# Usage:
#   sh manual_prepare.sh OPERATOR_LOG SCRATCH_REPO BASE_SHA PATCH TREE OUT CANDIDATE_ID \
#      HYPOTHESIS HARNESS ALLOWED_PATH...
# Never touches the real home; all paths are under the scratch directory.
set -eu

LOG=$1
REPO=$2
BASE=$3
PATCH=$4
TREE=$5
OUT=$6
CANDIDATE_ID=$7
HYPOTHESIS=$8
HARNESS=$9
shift 9
ALLOWED="$*"

TMPLOG="${LOG}.steps"
: > "$TMPLOG"

now() { python3 -c 'import time; print(time.time())'; }
record() { # record <step> <action> <seconds>
  printf '%s\t%s\t%s\n' "$1" "$2" "$3" >> "$TMPLOG"
}

step_start=$(now)
if [ -d "$TREE" ]; then
  git -C "$REPO" worktree remove --force "$TREE" >/dev/null 2>&1 || true
  rm -rf "$TREE"
fi
git -C "$REPO" worktree add --detach "$TREE" "$BASE" >/dev/null 2>&1
step_end=$(now)
record 1 "git worktree add --detach at base $BASE" "$(python3 -c "print(f'{$step_end-$step_start:.3f}')")"

step_start=$(now)
git -C "$TREE" apply "$PATCH"
step_end=$(now)
record 2 "git apply candidate patch" "$(python3 -c "print(f'{$step_end-$step_start:.3f}')")"

step_start=$(now)
git -C "$TREE" -c user.name=rsi-005 -c user.email=rsi-005@example.invalid commit -q -am "candidate ($CANDIDATE_ID): $HYPOTHESIS"
CANDIDATE_SHA=$(git -C "$TREE" rev-parse HEAD)
step_end=$(now)
record 3 "git commit candidate" "$(python3 -c "print(f'{$step_end-$step_start:.3f}')")"

step_start=$(now)
DIFF_SHA=$(git -C "$REPO" diff --binary --no-color --no-ext-diff --no-textconv "$BASE" "$CANDIDATE_SHA" | python3 -c 'import hashlib,sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())')
mkdir -p "$OUT"
python3 - "$OUT/manifest.json" "$CANDIDATE_ID" "$HYPOTHESIS" "$BASE" "$CANDIDATE_SHA" "$DIFF_SHA" "$TREE" "$ALLOWED" <<'PY'
import json, sys
path, cid, hypothesis, base, cand, diff, tree, allowed = sys.argv[1:9]
manifest = {
    "schema": "harness.rsi.candidate/v1",
    "id": cid,
    "host": "rsi-005-experiment",
    "hypothesis": hypothesis,
    "targets": ["source:rust/src/brief.rs"],
    "bad_evidence": ["external:rsi-005/bad"],
    "good_evidence": ["external:rsi-005/good"],
    "source": {
        "base_sha": base,
        "candidate_sha": cand,
        "diff_sha256": diff,
        "allowed_paths": allowed.split(),
        "rollback": "git revert --no-edit <candidate_sha>",
        "worktree": tree,
    },
}
open(path, "w").write(json.dumps(manifest, indent=2) + "\n")
PY
step_end=$(now)
record 4 "compute diff sha256 and write manifest.json" "$(python3 -c "print(f'{$step_end-$step_start:.3f}')")"

step_start=$(now)
HARNESS_HOME="${HARNESS_HOME:?HARNESS_HOME must be set}" "$HARNESS" -C "$REPO" rsi check "$OUT" > "${LOG}.check.txt"
step_end=$(now)
record 5 "harness rsi check validates candidate" "$(python3 -c "print(f'{$step_end-$step_start:.3f}')")"

python3 - "$TMPLOG" "$LOG" "$CANDIDATE_ID" <<'PY'
import json, sys
steps_file, log_path, cid = sys.argv[1:4]
steps = []
for line in open(steps_file):
    line = line.rstrip("\n")
    if not line:
        continue
    number, action, seconds = line.split("\t")
    steps.append({"step": int(number), "action": action, "seconds": float(seconds)})
total = round(sum(step["seconds"] for step in steps), 3)
log = {
    "schema": "harness.rsi005.operator-log/v1",
    "round_id": "rsi-005-r1",
    "candidate_id": cid,
    "mode": "manual",
    "steps": steps,
    "human_steps": len(steps),
    "human_seconds": total,
    "note": "Replay of the five manual operator steps, timed on this machine; round 1's candidate submission is attributed to a human operator.",
}
open(log_path, "w").write(json.dumps(log, indent=2) + "\n")
PY
rm -f "$TMPLOG"
echo "manual candidate prepared: $CANDIDATE_ID ($CANDIDATE_SHA)"
