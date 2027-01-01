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

## Review all projects and restore a task

Run `harness gc --tasks --all --dry-run` to review this engineer's entire board, including available projects.
The default runtime receives temporary IDs, project identifiers, states and redacted titles of up to 85 characters.
For offline review use `harness gc --tasks --all --runtime none --dry-run`.
Conflicting goal suggestions are discarded. The runtime groups work. Local checks decide eligibility.

Run `harness gc --tasks --all` in a human terminal to confirm the batch. Completed and cancelled
tasks are candidates. Open acceptance items, signs of incomplete delivery in summaries, dependencies
and incomplete evidence can keep completed tasks on the board. A narrow set of sync and CI follow-ups
can be superseded by a matching project, PR number and branch in local origin/main merge history.
Open tasks with evidence for every attested requirement can also qualify when every attested commit
belongs to the merged branch. Local merge history is not automatically fetched. Original verdicts survive. Groups commit sequentially. Repeat review after an interruption.

After eligibility checks, a second pass asks the same runtime to organize backlog and review items into project-specific goals. Large boards aim for 10 to 15 goals in total. Each goal highlights one task, prioritizing review. Unassigned and mixed-project entries remain visible by project. Grouping preserves all obligations. The brief expands up to 15 goals and the full review lists all members.

After confirmation, `harness brief` shows current and next work, normally three and seven tasks.
Explicitly urgent work can exceed the limit. Waiting work, items to review and backlog goals are counted
separately. Nonurgent queued tasks without a deadline go dormant after seven days without an update.
The view recomputes from current states without changing them. Before the first review a board with
over 20 records prompts for cleanup. Simple requests with the same project, title and goal and no
new requirements reuse an existing open task.

Inspect a record with `harness gc --restore-task T-a --dry-run`.
In your own terminal run `harness gc --restore-task T-a` to restore one original state.
Other group members stay archived. Retained evidence stays pinned. Removed duplicate timestamps cannot be recovered.
