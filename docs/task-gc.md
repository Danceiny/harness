# Archive tasks whose project directory is unavailable

[简体中文](task-gc.zh-CN.md)

Run `harness gc --tasks --dry-run` for a preview across this engineer's projects.
Dry runs automatically select the same agent as interactive review and may use provider quota. For an offline preview use `harness gc --tasks --dry-run --runtime none`. If the prompt exceeds 64 KiB, GC retries with temporary IDs and redacted titles alone, then falls back to rules if still too large.
A missing path can mean a moved checkout, a disconnected disk or lost access. Skip tasks
you expect to resume. Check for outstanding dependencies before approving a group.
Archiving preserves the original verdict, including missing acceptance. It removes the task
from progress and scheduling and makes the original record read-only.

In your terminal, `harness gc --tasks` reviews groups one by one. Only an explicit yes
applies a group. Plain interactive `harness gc` also performs normal resource cleanup.
For task review alone, use `--tasks`. Hooks using `harness gc --auto` never archive tasks.
A pipe or an agent session can preview but cannot approve.

## Choose how to group tasks

- `harness gc --runtime none` uses linked tasks, parent and fork relationships, goals,
  results, acceptance items and evidence. Choose this for local-only review.
- `harness gc --runtime auto` can use a current agent's JSON suggestion supplied in
  `HARNESS_GC_PROPOSAL`, for example `{"groups":[{"ids":["T-a","T-b"],"summary":"Shared fix"}]}`.
  Otherwise the CLI looks for Claude Code or Codex, preferring the configured scribe.
  Automatic analysis may send temporary IDs and redacted titles, goals and summaries to the
  selected provider and use its quota. The runtime only suggests groups and summaries.
- `harness gc --runtime claude` and `harness gc --runtime codex` override the choice
  for one invocation. Failure returns to rules without trying another provider.
  To preview runtime suggestions without applying them, add `--dry-run`.

## Inspect an archive

Use `harness gc --archived T-a` with the original ID to read the group.
`harness task show T-a` reads the original record. Use
`harness evidence list --all --task T-a` to find its evidence.

Before compacting repeated history, GC checks task versions, reads back the archive,
pins key evidence and checks each original link. Consecutive identical events retain
their latest timestamp. Lost timestamps cannot be restored. Final cited records and
representative failures remain available beyond normal expiry. Different output
is kept conservatively, so one cause can have multiple samples. Other logs remain
subject to the existing retention policy. If interrupted, rerun the review to
resume the pending group. A changed task or restored directory stops stale cleanup.
