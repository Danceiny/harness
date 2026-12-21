# Sample task run — one worker following the `harness-rd` draft

Issue #28 asks: "让一名 worker 按草案完成一个样例任务，报告首次可用时间、人工修改次数和交付证据。"
One headless worker ran one sample task following the reviewed `harness-rd` draft
(`experiments/org-01/drafts/harness-rd/`). The worker was the model
`ccs-claude-openai--deepseek-v4.1-flash-1214[1m]` via `claude -p --restricted` (CLI 2.1.353),
run by `run.py` in an empty scratch directory that held only a copy of the draft and `task.md`,
with a scratch `HOME` and `HARNESS_HOME` (never the real `~/.harness`).

## Result

| Measure | Value |
|---|---|
| Outcome | success (`is_error: false`, exit 0) |
| First-usable time | **42.8 s** after start (`first_usable_utc` 2026-12-21T07:07:27Z, when `out/APPROVAL.md` first existed non-empty; the Write tool call is stamped 07:07:27.456Z) |
| Total wall time | 51.5 s (started 2026-12-21T07:06:44Z, ended 07:07:36Z) |
| Human edits | **1** — a mechanical path rewrite: the worker wrote its file paths relative to its scratch work dir (`draft/...`); the reviewed copy under `out/APPROVAL.md` prefixes them `experiments/org-01/drafts/harness-rd/...` (18 occurrences). The worker's original is kept at `out/APPROVAL.worker.md`. No content change. |
| Turns / tool calls | 31 turns, 30 tool calls: 26 Read, 1 Glob, 2 Grep, 1 Write (one Write of the whole file; no rewrite) |
| Cost | 0.453 USD (input 20,920; cache read 90,880; output 6,688 tokens) |
| Deliverable check | `python3 experiments/org-01/sample-task/assert_out.py` → 10/10 pass, exit 0 |

## What the worker did

1. Listed the draft (`Glob **/*`), read `seats.json`, `manifest.toml`, `open-questions.md`,
   `approval.json`, `README.md`, `site.project.toml`, `task.md` and the pack bodies and bindings
   (26 reads in all).
2. Wrote `out/APPROVAL.md` (11,388 characters, 10 headings) answering the five points of
   `task.md`: who reviews (`reviewer`) and who approves (repository owner); what the reviewer
   checks (pack structure, the 8 open questions answered, the draft not in force); how approval is
   recorded (`approval.json` `status`/`approved`/`in_force`; pin only after); the unanswered-question
   path; and that nothing takes effect without approval.
3. Did not touch `draft/` (the draft copy was only read) and approved nothing.

## Evidence files

| File | What it is |
|---|---|
| `task.md` | The brief given to the worker |
| `run.py` | Runs the worker in a scratch directory and records the stream; `--model`, `--budget-usd`, `--timeout-s` |
| `result.stream.jsonl` | Full `stream-json` stream (timestamps on every event) |
| `result.summary.json` | Wall time, first-usable time, tool calls, cost, usage |
| `out/APPROVAL.md` | The reviewed deliverable (one mechanical path edit from the worker's output) |
| `out/APPROVAL.worker.md` | The worker's output as written |
| `assert_out.py` | Checks the deliverable against the task's "Done means" |

## Re-run

```sh
python3 experiments/org-01/sample-task/run.py --budget-usd 3.00 --timeout-s 420
python3 experiments/org-01/sample-task/assert_out.py
```

A re-run calls the model again, so the text and the wall time will differ; the check and the
shape should hold.
