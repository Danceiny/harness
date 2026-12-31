# Can a new reader act on the revised plan?

[简体中文](README.zh-CN.md)

The evaluator compares Codex and Claude Code **separately** with a common native Grok Build desktop reference. The 12 [public cases](calibration.json) rehearse the procedure. None counts toward the quality claim. **No live held-out run exists: no rollout, and no enabling of planning guidance by default, is based on fixtures.** A held-out trial without live readers or without a valid Grok Build reference reports **insufficient evidence** (`insufficient`), never a pass, and the score command exits 2.

## Dry run

From this directory, use Python 3.9+ with its standard library. Keep all trial files outside the checkout.

```sh
python3 -B -m unittest -q test_evaluate.py
trial=$(mktemp -d)
python3 -B evaluate.py freeze calibration.json > "$trial/order.json"
pin=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["pin"])' "$trial/order.json")
touch "$trial/rows.jsonl"
python3 -B evaluate.py score calibration.json "$pin" "$trial/rows.jsonl" > "$trial/report.json"
```

An empty run lists missing observations and exits 2. A rollout candidate returns 0 only when both hosts pass **and** every trace declares `provenance: "live"`. Calibration always reports `calibration`. Fixtures, synthetic or undeclared traces, missing rows, or a missing valid live reference give `insufficient` with a `reasons` list. Malformed trials return 1. The score command works offline. No models or accounts are used.

## Freeze before exposing prompts

1. Assign a separate evaluator. For calibration, copy the 12 observation rows in `order.json` into the trial log. Fill in what Grok actually asked, what changed, what was shown and how the next session acted. Keep unobserved fields marked. Record why each proposed mechanism survived or failed its counterexample.
2. For a real trial, pilot **different** tasks to choose the sample size, repetitions, readers, timeout and cost ceiling. In a private manifest following the public file, use `phase: heldout`, a new commit and cases, plus `minimum_tasks` (integer) and nonempty `pilot`, `executor`, `codex`, `claude` strings. Identify the executor model and each client build and drafting model. Fix the reference build, selection mode, isolated environment, tools, allowed materials, retry cap and common budget. For each case supply `id, stratum, input, answer, change`, unique rubric IDs in `criteria`, and the mandatory subset in `critical`. Keep answers, criteria and artifacts in evaluator custody. Check for semantic overlap manually. The script rejects public IDs and normalized prompt copies.
3. Substitute that manifest in both commands. Record the resulting pin independently **before** collection. It covers the protocol, assignment order, calibration and scorer. Never re-freeze after seeing outcomes. Preserve the manifest, order, original rows, traces and report together.
4. Each task and repeat has seven slots. Use one native Grok reference without harness history, plus `current`, `prompt` (writing guidance only) and `full` (including review) on each host. Fix the model within each host. Share only the input, then the same clarification answer and revision. Run in fresh sessions. Never select a best attempt. Only a failed Grok generation may be retried, within the frozen cap.
5. Strip source labels and file metadata, preserve layout and graphics, rotate the blind display order. Keep the order file away from readers. Evaluate the final revision with fresh human readers and one common executor model in independent sessions. Each reader sees one version per task across all arms and repeats. Drafters and reviewers cannot judge. Verify the first action and run an independent acceptance check. For a visual-only comparison, hold content fixed in a separate trial.

## Capture one JSON line per attempt

Example fields for the public dry run follow. Each row uses a distinct, non-symlink JSON trace beside the rows file. The trace repeats `id, repeat, arm, attempt, status`, binds `commit, client, executor` to the protocol, references dated records for `draft, revision, display, acceptance` and, for full runs, `review` including pre-review text and receipt, and declares `provenance`. Record the actual model and client version. For a failed generation supply `failure` instead. **Only a trace declaring `provenance: "live"` counts as evidence; anything else (a fixture, `synthetic`, or a missing declaration) leaves that host insufficient and can never produce `expand`.** Provenance is an operator declaration, not authentication: the evaluator must independently inspect the underlying records, identity, blind assignment and budget. The script checks structure and binding and reports trace hashes. A string alone cannot authenticate a real run.

```json
{"id":"handoff-1","repeat":1,"arm":"codex.full","attempt":1,"status":"ok","evidence":"a17.json","readers":[["reader-73",true,16]],"hits":["falsifier"],"first":true,"accepted":true,"vetoes":[],"overhead":{"reviews":1,"false_alarms":0,"rework":1,"interruptions":0,"latency_seconds":18,"cost":0}}
```

The trace `a17.json` beside the rows file carries its own declaration: `{"provenance":"live","commit":"…","executor":"…","client":"codex","id":"handoff-1","arm":"codex.full","repeat":1,"attempt":1,"status":"ok","draft":"…","revision":"…","display":"…","acceptance":"…","review":"…"}`. A dry-run fixture must not declare `live`.

- Repeat and attempt start at 1. Use a stable pseudonym, first-answer correctness and seconds per reader. A missing answer is false at the timeout. Enter rubric hits by ID. Public cases use `falsifier` when the counterexample is handled. List every critical error in `vetoes`, including omitted exceptions, rejected actions taken, stale proof or unauthorized execution.
- For `timeout` or `no_output` use empty readers and retain overhead and failures. Use one cost unit across all arms. A missing row means missing evidence. An explicit generation failure scores zero for all rates and the timeout for time. A wrong answer costs the timeout. Correct-only time is reported separately.

## Interpret the report

Each task gets equal weight after averaging readers and repeats. Coverage is the fraction of frozen criteria met. Handoff requires both the correct first action and independent acceptance. Subtract Grok from the candidate for rates and reverse the subtraction for time. Resample whole paired tasks within each stratum 20,000 times with the fixed seed. Report two-sided 95% percentile intervals.

A critical candidate error or a negative upper bound fails that host. All four lower bounds must be nonnegative. A crossing interval, fewer than two tasks per stratum, insufficient pilot-derived size, missing candidate data, missing valid live reference or any non-live trace leaves that host `insufficient` and prevents a pass. Exact ties across every task and metric apply only to this set. Both hosts must pass before considering expansion. Inspect the three arms per host for added value, interruptions, latency and cost. Repeat after client, model or method changes with fixed and fresh cases.

## Held-out checklist

This checklist is the gate before any rollout; none of it has been run. Record each item with the private manifest, rows, traces and report, and leave an item open rather than filling it with a fixture:

1. A separate evaluator freezes the private `phase: "heldout"` manifest and the `pin` before collection; it carries a different commit and cases disjoint from the 12 public prompts, with `criteria`, `critical`, `pilot`, `executor`, `codex`, `claude` and `minimum_tasks`. The pilot fixes sample size, repeats, readers, timeout and cost ceiling.
2. Both hosts (Codex CLI and Claude Code CLI) and the native Grok Build desktop Plan reference are live builds with recorded client versions and models. Each arm is run in a fresh isolated session; only a failed Grok generation is retried within the frozen cap.
3. The executor model is fixed and independent sessions run each arm; human readers are fresh, blind to arm and see one version per task. Drafters and reviewers do not judge.
4. Each attempt has its own non-symlink trace with `provenance: "live"`, the audit records and an independent inspection of identity, blind assignment and budget. Read-only or offline checks in this repository are fixtures and never count.
5. Both hosts separately show `verdict: "pass"` with `live: true` and `expand: true`. Until then the report is `insufficient` and **no rollout is made based on fixtures**.

Current conclusion: **no held-out run; no rollout; insufficient evidence** — live Grok Build Plan reference and paid/live readers are not available here, and no fixture result is reported as a pass.
