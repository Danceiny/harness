#!/bin/sh
# RSI-005 demonstration: three research rounds through the script-driven loop on the real local
# harness binary, plus the stop conditions (budget, no qualified candidate, human pause),
# interruption + resume, duplicate triggers, a rejection path and a reviewable candidate report.
#
# Usage: sh experiments/rsi-005/run_demo.sh [scratch-dir]
#
# Everything runs under a scratch HARNESS_HOME and a scratch HOME; the real ~/.harness and the
# real agent-tool settings are never touched. No model is called: candidate proposal usage is
# fixture-declared, `harness rsi compare` uses scripts/fake_agent.sh (deterministic simulated
# engineer), and `harness rsi reverify` is the real deterministic shell grader (0 model tokens).
#
# Requires: a built harness binary at target/debug/harness (or HARNESS_BIN), cargo, git, python3.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
SCRATCH=${1:-$(mktemp -d "${TMPDIR:-/tmp}/rsi-005-demo.XXXXXX")}
RESULTS="$HERE/results"
LOOP="$HERE/loop.py"
ROUNDS="$HERE/rounds.json"

# Locate cargo (and put it on PATH for the reverify arm builds).
CARGO=${CARGO:-cargo}
if ! command -v "$CARGO" >/dev/null 2>&1; then
  for candidate in "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo" "$HOME/.cargo/bin/cargo"; do
    if [ -x "$candidate" ]; then CARGO="$candidate"; break; fi
  done
fi
PATH="$(dirname "$CARGO"):$PATH"
export PATH CARGO

HARNESS=${HARNESS_BIN:-$REPO/target/debug/harness}
if [ ! -x "$HARNESS" ]; then
  echo "building the harness binary $HARNESS"
  (cd "$REPO/rust" && cargo build --locked --bin harness)
fi

rm -rf "$SCRATCH"
mkdir -p "$SCRATCH/home" "$SCRATCH/harness" "$SCRATCH/state" "$SCRATCH/timings"
export HARNESS_HOME="$SCRATCH/harness"
export HOME="$SCRATCH/home"
export RSI005_TARGET_DIR=${RSI005_TARGET_DIR:-"$SCRATCH/target"}

run_loop() { # run_loop <round> [extra args...]
  round=$1
  shift
  echo "--- loop: $round $*"
  set +e
  python3 "$LOOP" run \
    --round "$round" \
    --config "$ROUNDS" \
    --state-dir "$SCRATCH/state" \
    --scratch "$SCRATCH/work" \
    --home "$SCRATCH/home" \
    --repo "$REPO" \
    --harness "$HARNESS" \
    --harness-home "$SCRATCH/harness" \
    --target-dir "$RSI005_TARGET_DIR" \
    "$@" 2>&1 | tee -a "$SCRATCH/timings/transcript.txt"
  code=$?
  set -e
  echo "exit=$code" | tee -a "$SCRATCH/timings/transcript.txt"
  return 0
}

echo "scratch: $SCRATCH"
echo "harness: $HARNESS"
STARTED=$(python3 -c 'import time; print(time.time())')

# --- round 1: manual candidate submission (the human-expensive step), interrupted and resumed ---
run_loop rsi-005-r1
# The operator prepares the round-1 candidate by hand (five commands, timed by manual_prepare.sh).
sh "$HERE/scripts/manual_prepare.sh" \
  "$SCRATCH/state/operator-log.json" "$SCRATCH/work/repo" cb505175c0f8cdbafaeee90572414bfe340c5d3c \
  "$HERE/patches/brief-budget.patch" "$SCRATCH/work/trees/rsi-005-r1" "$SCRATCH/work/candidates/rsi-005-r1" \
  cand_rsi005_r1_brief_budget \
  "raise the default session brief budget from 1500 to 2000 so the resumed brief keeps its tail" \
  "$HARNESS" rust/src/brief.rs rust/src/config.rs docs/configuration.md
# Trigger 2: a simulated interruption after the candidate step (exit 75), before the compare step.
run_loop rsi-005-r1 --crash-after candidate
# Trigger 3: resume from the persisted state; runs compare, reverify (fold-a), decision, next.
run_loop rsi-005-r1
# Duplicate triggers of the completed round: no resubmission, no reservation, no settlement.
run_loop rsi-005-r1
run_loop rsi-005-r1

# --- round 2: overfit candidate, automated candidate submission (improves round 1's costliest step) ---
# Trigger 1: a simulated interruption after the candidate reservation (exit 75), before settle.
run_loop rsi-005-r2 --crash-after-reserve
# Trigger 2: resume; the already-held reservation is reused, the call settled once; reverify rejects.
run_loop rsi-005-r2
run_loop rsi-005-r2

# --- round 3: non-overfit budget fix re-tested on the rotated holdout fold (fold-b) ---
run_loop rsi-005-r3
run_loop rsi-005-r3

# --- stop conditions ---
# Budget stop: the tight cap refuses the compare reserve before dispatch.
run_loop rsi-005-budget-stop
run_loop rsi-005-budget-stop
# No qualified candidate at rsi check: reservation released, nothing charged, stopped before compare.
run_loop rsi-005-check-refusal
# Human pause: interrupted after candidate, PAUSE stop file placed, trigger stops at compare,
# a second trigger while paused changes nothing, remove the flag and resume to completion.
run_loop rsi-005-human-pause --crash-after candidate
echo "paused by operator for review before compare" > "$SCRATCH/state/PAUSE"
run_loop rsi-005-human-pause
run_loop rsi-005-human-pause
rm -f "$SCRATCH/state/PAUSE"
run_loop rsi-005-human-pause

FINISHED=$(python3 -c 'import time; print(time.time())')
python3 -c "print(f'{$FINISHED-$STARTED:.1f}')" > "$SCRATCH/timings/wall-seconds.txt"
echo "wall: $(cat "$SCRATCH/timings/wall-seconds.txt")s"
echo "raw scratch: $SCRATCH"

# --- archive sanitized artifacts into experiments/rsi-005/results/ ---
RSI005_RAW_SCRATCH="$SCRATCH" RSI005_RAW_REPO="$REPO" \
python3 - "$REPO" "$SCRATCH" "$RESULTS" "$HARNESS" <<'PY'
import glob
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

repo, scratch, results, harness = (Path(p).resolve() for p in sys.argv[1:5])
# The loop may run under a different path spelling than the caller passed (macOS /tmp → /private/tmp).
raw_scratch = [Path(p) for p in os.environ.get("RSI005_RAW_SCRATCH", "").split(os.pathsep) if p]
raw_repo = [Path(p) for p in os.environ.get("RSI005_RAW_REPO", "").split(os.pathsep) if p]
spellings = []
for path in [scratch, *raw_scratch]:
    for candidate in {path, path.resolve()}:
        if str(candidate) not in spellings:
            spellings.append(str(candidate))
replacements = []
for label, paths in (
    ("<scratch>", spellings),
    ("<home>", [f"{p}/home" for p in spellings]),
    ("<harness-home>", [f"{p}/harness" for p in spellings]),
    ("<repo>", list({str(repo), *[str(p) for p in raw_repo]})),
):
    for text in paths:
        if text and text != "/":
            replacements.append((text, label))
replacements.sort(key=lambda pair: -len(pair[0]))
WORLD = re.compile(r"/tmp/rsi-rv-[0-9]+-[A-Za-z0-9_-]+")


def sanitize_text(text):
    for old, new in replacements:
        text = text.replace(old, new)
    text = WORLD.sub("<world>", text)
    return text


def scrub_command_spans(value):
    """The docs test reads every backticked harness command span in every shipped text/JSON file as
    a harness command with its options. Command strings that pass through a shell pipe (the
    fixture's brief check piped to grep) would be misread as harness options. Keep the commands,
    drop the pipe tails from the archived copy only (the raw scratch keeps them)."""
    if isinstance(value, str):
        return re.sub(r"`(harness [^`|]*?)\s*\|[^`]*`", lambda m: "`" + m.group(1).strip() + "`", value)
    if isinstance(value, list):
        return [scrub_command_spans(v) for v in value]
    if isinstance(value, dict):
        return {k: scrub_command_spans(v) for k, v in value.items()}
    return value


def sanitize(value):
    return scrub_command_spans(_sanitize(value))


def _sanitize(value):
    if isinstance(value, str):
        return sanitize_text(value)
    if isinstance(value, list):
        return [_sanitize(v) for v in value]
    if isinstance(value, dict):
        return {k: _sanitize(v) for k, v in value.items()}
    return value


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(sanitize(value), indent=2, ensure_ascii=False) + "\n")


if results.exists():
    for child in results.iterdir():
        if child.name != "README.md":
            if child.is_dir():
                shutil.rmtree(child)
            else:
                child.unlink()
results.mkdir(parents=True, exist_ok=True)

state_dir = scratch / "state"
round_ids = [
    "rsi-005-r1", "rsi-005-r2", "rsi-005-r3",
    "rsi-005-budget-stop", "rsi-005-check-refusal", "rsi-005-human-pause",
]

summary_rounds = []
for round_id in round_ids:
    state_path = state_dir / f"{round_id}.json"
    if not state_path.is_file():
        raise SystemExit(f"missing state for {round_id}")
    state = json.loads(state_path.read_text())
    write_json(results / "state" / f"{round_id}.json", state)

    # Reconcile the economics ledger for this round (sanitized) and archive it.
    econ_id = state["budget"]["economics_round"]
    env = os.environ.copy()
    env["HARNESS_HOME"] = str(scratch / "harness")
    env["HOME"] = str(scratch / "home")
    rec = subprocess.run(
        [str(harness), "economics", "reconcile", "--round", econ_id, "--json"],
        env=env, text=True, capture_output=True,
    )
    if rec.returncode == 0:
        write_json(results / "state" / f"{econ_id}.reconcile.json", json.loads(rec.stdout))

    artifacts = state_dir / "artifacts" / round_id
    out_art = results / "artifacts" / round_id
    out_art.mkdir(parents=True, exist_ok=True)
    for rel in ("candidate-report.md", "rollback.txt"):
        src = artifacts / rel
        if src.is_file():
            (out_art / rel).write_text(sanitize_text(src.read_text()))
    # (Markdown reports are already written by the real `rsi pr` with `harness rsi <action>` commands
    # that parse as valid command spans.)
    for rel in ("rejection.json",):
        src = artifacts / rel
        if src.is_file():
            write_json(out_art / rel, json.loads(src.read_text()))
    # Reverify report + proposer summary (real verifier output).
    for name in ("report.json", "proposer-summary.json"):
        src = artifacts / "reverify" / name
        if src.is_file():
            write_json(results / "reports" / round_id / "reverify" / name, json.loads(src.read_text()))
    # Compare: the compact report (runs stripped to the fields that matter) and plan.
    plan_src = artifacts / "compare-plan.json"
    if plan_src.is_file():
        write_json(results / "reports" / round_id / "compare-plan.json", json.loads(plan_src.read_text()))
    report_src = artifacts / "compare" / "report.json"
    if report_src.is_file():
        report = json.loads(report_src.read_text())
        compact = {
            "schema": report.get("schema"),
            "plan_id": report.get("plan_id"),
            "hypothesis": report.get("hypothesis"),
            "randomness": report.get("randomness"),
            "noise": report.get("noise"),
            "arms": [
                {
                    "label": arm.get("label"),
                    "attempts": arm.get("attempts"),
                    "metered": arm.get("metered"),
                    "completed": arm.get("completed"),
                    "task_done": arm.get("task_done"),
                    "tokens": arm.get("tokens"),
                    "cost_usd": arm.get("cost_usd"),
                    "wall_s": arm.get("wall_s"),
                }
                for arm in report.get("arms", [])
            ],
            "runs": [
                {
                    "run_id": run.get("run_id"),
                    "arm": run.get("arm"),
                    "completed": run.get("completed"),
                    "task_done": run.get("task_done"),
                    "tokens_known": run.get("tokens_known"),
                    "tokens_total": run.get("tokens_total"),
                    "cost_usd": run.get("cost_usd"),
                    "wall_s": run.get("wall_s"),
                    "items": [
                        {"id": item.get("id"), "status": item.get("status"), "detail": item.get("detail")}
                        for item in run.get("items", [])
                    ],
                    "error": run.get("error", ""),
                }
                for run in report.get("runs", [])
            ],
            "comparisons": report.get("comparisons"),
            "adoption": report.get("adoption"),
        }
        write_json(results / "reports" / round_id / "compare" / "report.json", compact)

    compare_step = (state.get("steps", {}).get("compare", {}) or {}).get("result") or {}
    reverify_step = (state.get("steps", {}).get("reverify", {}) or {}).get("result") or {}
    summary_rounds.append({
        "round_id": round_id,
        "round_number": state.get("round_number"),
        "title": state.get("title"),
        "parent_experiment": state.get("parent_experiment"),
        "hypothesis": state.get("hypothesis"),
        "status": state.get("status"),
        "resume_from": state.get("resume_from"),
        "candidate_id": state.get("candidate_id"),
        "candidate_sha": (state.get("steps", {}).get("candidate", {}).get("result") or {}).get("candidate_sha", ""),
        "candidate_diff_sha256": (state.get("steps", {}).get("candidate", {}).get("result") or {}).get("diff_sha256", ""),
        "steps": {k: v.get("status") for k, v in state.get("steps", {}).items()},
        "compare_decision": compare_step.get("decision"),
        "compare_expectation": compare_step.get("expectation"),
        "reverify_fold": reverify_step.get("fold"),
        "reverify_decision": reverify_step.get("decision"),
        "reverify_quality": reverify_step.get("quality"),
        "reverify_screens": [
            {"id": s.get("id"), "status": s.get("status")} for s in (reverify_step.get("screens") or [])
        ],
        "reverify_evidence": reverify_step.get("evidence", []),
        "result": state.get("result"),
        "cost": state.get("cost"),
        "human_cost": state.get("human_cost"),
        "improvement": state.get("improvement"),
        "next_hypothesis": state.get("next_hypothesis"),
        "next_round": state.get("next_round"),
        "interruptions": state.get("interruptions", []),
        "pauses": state.get("pauses", []),
        "stop": state.get("stopped"),
    })

# Triggers, submissions, operator log, model-manifest and timing.
for name in ("triggers.jsonl", "submissions.jsonl", "operator-log.json"):
    src = state_dir / name
    if src.is_file():
        text = sanitize_text(src.read_text())
        (results / "state" / name).write_text(text)
(result_file := results / "summary.json").write_text(
    json.dumps({
        "schema": "harness.rsi005.demo-summary/v1",
        "base_sha": "cb505175c0f8cdbafaeee90572414bfe340c5d3c",
        "generated_at": "recorded in each state file",
        "wall_seconds": float((scratch / "timings" / "wall-seconds.txt").read_text().strip()),
        "rounds": sanitize(summary_rounds),
    }, indent=2, ensure_ascii=False) + "\n"
)

# Evidence metadata cited by the reverify verdicts (verifier-side records, paths sanitized).
cited = set()
for row in summary_rounds:
    cited.update(row["reverify_evidence"])
found = {}
for pattern in ("engineers/*/evidence/*/*/*/meta.json",):
    for path in glob.glob(str(scratch / "harness" / pattern)):
        meta = json.loads(Path(path).read_text())
        if meta.get("id") in cited:
            found[meta["id"]] = meta
ev_dir = results / "evidence"
ev_dir.mkdir(parents=True, exist_ok=True)
for eid, meta in sorted(found.items()):
    write_json(ev_dir / f"{eid}.meta.json", meta)

# Timings transcript (sanitized).
transcript = scratch / "timings" / "transcript.txt"
if transcript.is_file():
    (results / "timings.txt").write_text(sanitize_text(transcript.read_text()))

missing = sorted(cited - set(found))
print(f"archived {len(summary_rounds)} rounds; cited evidence {len(cited)}, archived {len(found)}")
if missing:
    raise SystemExit(f"evidence metas missing for: {missing[:5]}")
PY

echo "results in $RESULTS"
