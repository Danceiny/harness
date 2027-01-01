# Local task and session governance

[简体中文](governance.zh-CN.md)

Share a single execution entry while each original task keeps its own deadline, dependencies, evidence and
acceptance. Requests recovered from history wait outside the work queue until you explicitly promote them.

## Opt in

Use your terminal or a registered workbench. Enabling allows local discovery and retention of your
[past sessions](sessions.md) across projects. Check the engineer routes on shared machines first.

```sh
harness govern enable
harness govern tick --json
harness govern overview --json
```

Saves and handoffs flag changed tasks. Session end starts a short background batch.
Run `harness govern watch` to handle changes and poll every 15 minutes without an open agent session.
Stop with Ctrl-C. The first batch and daily sweeps discover sources. Pass
`{"import":false,"limit":12,"budget_ms":5000}` to tick for an incremental batch. The budget is checked
between items. Source discovery, index reads and a single large item can exceed it.
Reports include elapsed time, cursor, gaps and pending counts. `harness govern overview --json` returns the same
`gaps` lines as its `notices` and under `gaps`: records that cannot be read, carry an unknown state or name
another task id than their directory are listed once each and never counted as tasks.

`harness govern pause` suspends further batches and automatic recall. An in-flight read may continue.
Existing relationships, evidence protection, inspection and undo stay available. Enable again to resume.
Before downgrading, undo shared execution and check retained evidence. Removing the engineer's
`governance/` directory loses the undo records.

## Agent review

`harness govern guide` describes the interface shared by the CLI, current agent and workbench.
Pass an action after `govern`, use `--request -` to read one JSON object from stdin and `--json` for one-line output.
The scheduler makes no model calls. Without an agent authorized to read the material, candidates remain pending.
Sending excerpts to a model still requires [separate approval](sessions.md).

1. Use `scan` for changed tasks, `{"all":true,"offset":0,"limit":6}` for a page, or `{"tasks":["T-a","T-b"]}` for selected tasks.
   Compare goals, current corrections, handoffs, unanswered questions, evidence versions and obligations.
2. Send `review` with `kind`, ordered `tasks`, the corresponding subset of `versions` and a `reason`
   identifying the common action and independent obligations. Use `related` for context only or `separate` to leave work independent.
   A `merge` selects the first eligible member. Different branches, baselines, dependencies or outstanding approvals
   preclude a direct merge. Active writers get a coordination notice. Changes require another review.
3. For `compact`, supply `text` sized to the risk, reader and remaining budget. Tasks in a project can share a brief.
   The scan's `budget` bounds recalled prose. Original constraints and evidence stay separate.
4. For `learn`, use `scope` of `task` or `project` with `text`. A `general` method requires independent sources from
   two projects and a `method` from the guide. Only built-in generic wording crosses projects automatically.
   Source changes withdraw recall. This does not publish rules or write long-term memory.
5. Inspect `overview`. Pass an operation's `id` and `revision` to `undo` to withdraw the relationship and dependent
   summaries without rolling back newer evidence. Undo cannot retract external actions.

## Deciding what to offer next

A queue entry can still need a review after another task delivered the work. Check the original
request, later handoffs, outstanding commitments and the evidence version. Use `related` to link
a design, its implementation and verification when each has a different obligation. A merged PR
alone cannot sign off any of them.

`harness board --json` and `scan` return `queue_action` on queued and paused rows. The workbench
shows the same decision. Only `execute` and a due observation (`observe`) are candidates for a queue
request. A shared follower points to `queue_leader`. A hold or unsatisfied dependency stays blocked.
Original IDs remain available for manual inspection and acceptance.

- A task with every custom item attested goes to `review`. Explicit planning-only wording can
  suggest `plan`. Neither changes the original scope or the acceptance checks.
- A follow-up created by `harness task watch` waits until the observation time. An ordinary
  deadline never delays the start of work.
- For a reviewed task, send a single-task `review` with `kind` set to `queue`. Use `scope` of
  `review`, `plan`, `confirm` or `wait`. Only `wait` takes an `until` timestamp. For example,
  a check on a later date can use the following request with the ID and version from `scan`.

```json
{"kind":"queue","tasks":["T-a"],"versions":{"T-a":"version-from-scan"},"scope":"wait","until":"2027-01-05T08:00:00Z","reason":"Collect the full observation window before measuring."}
```

New evidence or a correction makes a prior decision require confirmation. Undo the old operation
by ID and revision before replacing it. Undo preserves the task and all evidence. A queue decision
cannot grant authority. To request another item explicitly, say “Continue the queue.”

### When the queue is clean

Account for every original ID. In `harness govern overview --json`, `stats.queue` counts queued
and paused records by their current action. The counts must add up to the inventory. Only
distinct, authorized work that can start now belongs in automatic dispatch.

| Remaining obligation | Exit condition |
|---|---|
| Review | Check the version, evidence and outstanding sign-offs. Close through the original checks or retain the specific missing step. |
| Planning | Record the decision or open question. Only a new instruction can expand scope. |
| Waiting | Record the trigger. At the observation time offer the follow-up, without repeating the original delivery. |
| Shared | Expose the execution owner. Resolve acceptance and dependencies for each original separately. |
| Confirmation or dependency | Name the missing fact or prerequisite. Re-evaluate when it changes. |
| Execution | Record the outcome and verify it against the original request. Keep any remaining obligation visible. |

For a 13-record regression fixture, eight prior deliveries need evidence review, one task
permits discussion only, three observations are scheduled and one defect needs investigation.
The queue should offer one investigation. That is a routing check. Cleanup still requires
resolving the eight reviews. Repeating the inventory must not create another task, dispatch
the same work twice, advance a future check or interrupt an unrelated answer.

## Historical backlog

Use `history-list` with `{"pending":true}`. Call `history-read` with the `session`, `version` and zero-based
`page` until all pages have been read. Check questions, replies, later corrections, withdrawals and existing deliveries.
Automated and subagent accounts are leads only. So is a message with the role `given`: a program or another session
wrote it, not the person. Leave uncertain sessions pending. Historical text grants no authority.

Supply `history-review` with that session and version, ordered page `receipts` and an array of `items`.
Each needs a one-based `turn`, verbatim `quote`, short `title` and a `reason` why the request still stands.
Include only explicit, outstanding and untracked requests. An empty list means none remain.
These records cannot claim focus, run workers or block stopping. Pass `id` and `revision` to `history-undo` to
dismiss a registration or, as the person, `history-promote` to move it into the queue.

## Retention

`retention-preview` reports protected and eligible days, bytes and session records. Use `retention-protect`
with `evidence` and `reason` to pin a counterexample. `retention-unprotect` removes only an explicit pin.
Keep entire days containing critical outputs. Routine collection leaves evidence and sessions alone after opt-in.
Use `retention-archive` and `retention-restore` for reversible compression of local copies in the current project.
`retention-purge` requires the preview's `revision` and separate authorization matching that scope.
Preview again if the material changes. Host originals stay outside cleanup.

## Workbench batches and model budgets

Local scanning does not authorize model calls. In scheduling settings, review the configured scribe, permission to send redacted task fields, daily token budget and validation sublimit. Enable global defaults first. Projects can inherit, disable, lower limits or choose manual, idle or scheduled runs. Changing the named model requires renewed authorization. Raw session history remains outside this permission.

Run next batch selects up to 12 source versions in the chosen project. Only an explicit all-authorized selection spans projects. Changing the view leaves queued work in its original scope. Discovery still reads the local task index. Historical requests stay unassigned. The latest 24 completed items can show redacted originals when versions still match.

Idle mode checks once a minute. Scheduled mode uses the configured interval. The local runner admits one item at a time after user work. Policy changes, enabling local governance and session end can wake it. Pause waits for the current item. Cancel preserves completed work. Force stop attempts to interrupt the worker and cannot reverse charges. Recovery leaves interrupted calls with unknown outcomes for reconciliation.

Each UTC day, admission estimates 32,768 tokens per call and 65,536 per paired check. Actual usage can exceed estimates. Unknown usage holds further dispatch for that day. Each validation counts against both limits.

Record explicit reuse with `harness govern cite --request - --json` and an object containing artifact id and destination task. The panel separates recall, display and citation. Sampling takes the first of every ten artifacts per project, kind and redacted JSON source length (under 1,024, 1,024–4,095 or at least 4,096 Unicode scalar values). Older records without a measured length and repair attempts do not advance the count. Paired replays extract requirements without running business actions. Confirmed omissions quarantine a version. Ambiguous results get one more check. A repair must pass before publication. Net estimates use cited samples with comparable prices. Missing prices remain unknown.
