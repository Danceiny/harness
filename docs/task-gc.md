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

Review groups all retained tasks by project, aiming for 10 to 15 goals overall. Open asks, drafts and unresolved approvals prevent archival.
After confirmation, read `harness board --goals` or use `harness board --goals --json` for every member, title and signal.
Each read recomputes status and next work. New children follow their parent's goal within a project. Confirmed reviews persist goal membership. Offline reviews and model failures reuse saved goals for retained tasks.
For new arrivals, exact long titles or goal statements and issue numbers are project-local clues. A branch or four-word
title prefix needs at least two saved examples. Branch matches also require a shared title word. Conflicting or missing matches stay unassigned. A read does not persist
changes. Confirm a review to save assignments. Without a saved grouping the first offline review cannot infer semantic goals.
The default `harness brief` groups new or changed decisions, risks and acceptance milestones by goal. Cleared events can recur.
Set HARNESS_GOAL_OWNER to match a personal alias. Pending approvals and personal choices are decisions. The JSON field `signals` retains the workflow record, including overdue tasks,
blockers, stale requests and internal reviews. Only `alerts` populate goal attention and brief notifications.
These cover decisions, explicit personal sign-off requests, urgent work, documented incidents or exposures,
critical windows and expired waivers. A completed checklist alone does not request personal sign-off.
When Claude Code reports HTTP 429 on its output, GC retries after 5 and 20 seconds within the runtime budget.
Check the runtime source before treating a rule fallback as an agent review.
Checks run when reading the brief. They do not send messages, approve requests, close tasks or start agents.
Simple requests with the same project, title and goal and no
new requirements reuse an existing open task.

Inspect a record with `harness gc --restore-task T-a --dry-run`.
In your own terminal run `harness gc --restore-task T-a` to restore one original state.
Other group members stay archived. Retained evidence stays pinned. Removed duplicate timestamps cannot be recovered.

### Overdue review

`harness board --goals --json` checks retained tasks against their deadlines, recorded schedule changes,
open acceptance criteria and the current repository's merge history. Without a change record only the saved date is known.
A matching branch is a lead. Signed revisions must belong to the merged branch and the merge must postdate task creation.
A merge proves neither deployment nor acceptance. An independent review path keeps the question open for verification.
Related requests to open a PR on the same project and branch may share a decision when their signed revisions share lineage.
Each authorization still needs separate verification.

Use `harness board --goals --json --runtime codex` or `harness board --goals --json --runtime claude` for next-step suggestions.
Full task review also runs this pass using the selected runtime. Input includes aliases, redacted titles, creation and due dates,
counts of schedule changes, outstanding criteria and merge matches, and local responsibility.
The `overdue_review` field records source and coverage. Suggestions cannot change deadlines, approvals or archive eligibility.
Local checks remain available when a runtime fails.

### Goal routing rules

On first grouping the agent proposes literal keywords and exclusions from goals and member titles.
Confirmation saves rules locally with each goal. The next agent-assisted review can fill missing rules.
Use `harness gc --tasks --all --runtime none` offline. Parent and explicit matches take precedence.
Otherwise score titles, goals and branches within a project. Close scores remain unassigned.
With saved rules an agent-assisted review submits only unassigned work with the goal catalog for batch review.
Inspect `batch_review` for source and counts. Confirmation saves assignments without changing acceptance,
permissions or archive eligibility.

### Regression checks after review

After batch review the agent proposes literal terms and exclusions prefixed with `!`.
Previously saved same-project assignments serve as reference cases except those marked
`unverified`. Each change must correct a prediction or defer a wrong prediction or explicitly exclude a recorded wrong destination without
losing any correct match or introducing a different wrong prediction. Inspect `learning`
before confirmation. Automatically assigned records do not grade subsequent proposals.
Prior assignments are a reference, not independent evidence of business correctness.
No rule changes task status, archive eligibility or authorization.

### Testing a fallback policy on task families

When a task has no explicit match or keyword answer, the goal board can use
a project-local voting policy. It uses saved examples that are not marked unverified.
The board recomputes the policy in memory. No model, settings change or generated executable is needed.
Related examples connected through a shared parent, the same work branch, or an identical title
count as one family. For each project, replay removes each family in turn from the vote.
The board compares title and goal evidence, minimum support and winning margin.
Each destination must have zero wrong predictions and recover at least two
families missed by the keyword rules. Each live cue must still meet minimum support
after losing one witness. Otherwise the board abstains. The replay
is a selection criterion, not an estimate of accuracy on future work.

Inspect `routing_policy` in `harness board --goals --json --runtime none` for the
selected settings, rejected candidate count and supporting families for new assignments.
The policy cannot override an explicit conflict, move a saved member, resolve an
approval or make an archive eligible. A suggested assignment stays unverified.

### Learning an offline goal program

After saving a board with reviewed goal memberships, run
`harness board --goals --json --evolve --runtime codex` or
`harness board --goals --json --evolve --runtime claude`. Use
`harness board --goals --json --evolve --runtime auto` to select an available CLI.
This explicitly sends the goal catalog, shortened task titles and intent from training
misses, prior clauses and training counterexamples to the selected runtime.
The agent can propose up to three rounds of new instructions. Each instruction combines
required groups of alternative phrases with an optional exclusion and a destination.
Only the local interpreter runs these instructions. A conflict leaves the task unassigned.

The board withholds families of related tasks from the prompt. It rejects instructions
that misroute a reference example, and runs the resulting program against the whole
routing pipeline with the withheld memberships removed. To replace the current program
it must recover at least two withheld families without any regression. These internal
checks select a program. Measure future performance separately with untouched examples.

A passing program and its predecessor are saved locally with the board. An unavailable
runtime cannot supply a new candidate. Inspect the audit in `goal_program` and the
matched instructions in `program_decisions` with
`harness board --goals --json --runtime none`. Use
`harness board --goals --json --rollback` to revert the last promotion once. This
does not change existing task memberships, reminders, approvals or archive eligibility.

### Repairing a reviewed misclassification

Use `harness board --goals --json --evolve --runtime codex --feedback reviewed.json`
with a JSON object mapping task IDs to reviewed goal names in their own projects.
The review pass temporarily hides the supplied memberships. It tries removing
the matching positive keyword or the matching learned instructions and checks
whether the wrong prediction changes. It sends the responsible rules, reviewed
mistakes and affected positive examples to the runtime for replacement.
A repair must correct the mistakes without losing existing correct answers or
adding errors. No task-specific override is installed. The regular program
rollback also restores keywords removed by the repair. If the keyword list has
changed since then, rollback stops to preserve the newer edits.

### Learning from unassigned reviews

Include unassigned tasks in the same feedback file. The learner treats a missing
prediction as a failure. It gives the runtime the reviewed failures, truncated
training titles, goal catalog, active scorer and previous search results. It withholds
related task families from fitting and from the training examples in the prompt.
The runtime proposes up to eight scoring programs and chooses how to weight correct
answers per task, recall per goal and wrong answers during candidate ranking.
The denominator includes abstentions.

Each program chooses word or character features, the relative weight of the task
description, minimum document frequency, neighbor count, evidence weights and
confidence thresholds. It may supply vocabulary for the goal descriptions. The local
interpreter compares tasks with those descriptions, class centroids and neighbors
using TF-IDF within a project. It rebuilds the index from confirmed members and
leaves ties unassigned. Earlier routing stages keep precedence.

Promotion requires gains on both the family check and the reviewed board, with no
new mistakes or lost correct predictions on either check or the combined replay.
The board also hides each family in turn across four folds. A regression in any
fold blocks promotion, even if the overall score rises.
The highest ranked experiment can fail this check. A rejected search stores only
the latest diagnosis, scores and a bounded set of reviewed failure excerpts in
the local portfolio for the next feedback run. It leaves the active program intact.
Use fresh examples after freezing each version to measure generalization.
