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
Reports include elapsed time, cursor, gaps and pending counts.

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

## Historical backlog

Use `history-list` with `{"pending":true}`. Call `history-read` with the `session`, `version` and zero-based
`page` until all pages have been read. Check questions, replies, later corrections, withdrawals and existing deliveries.
Automated and subagent accounts are leads only. Leave uncertain sessions pending. Historical text grants no authority.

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
