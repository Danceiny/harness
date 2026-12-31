# M1 · Priority and cost of delay

[简体中文](M1-priority.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#185](https://github.com/Danceiny/harness/issues/185) |

**Which task should run next, and why?** A documentation update due eight days ago can wait behind a new
outage. If that update is the only way to unblock recovery, the reason for doing it first changes.

## Requirement and scope

The board explains the level and records changes as facts evolve. The scheduler chooses among eligible tasks.
A level never grants permission, clears a dependency or changes the human's focus. Verification depth belongs
to [M2](M2-verification-depth.md) and time spent on one problem to [M3](M3-no-tunnel-vision.md).

## Design

### Decide the level

Use the urgency and importance questions separately. What will be lost by waiting? Who depends on the result?
A normal deadline drives the clock. The old rule counted any remaining time of 24 hours or less, including
negative durations, as urgent. Combined with default importance, this made routine work stay P0 after expiry.

| Level | Evidence | When to reconsider |
|---|---|---|
| P0 | Continuing damage with a fact, or a closing window with an irreversible consequence that requires action now | Damage stops or the window closes |
| P1 | A concrete commitment or critical business impact, including a prerequisite blocking delivery | The commitment or dependency changes |
| P2 | Ordinary work, also the fallback when evidence is missing | The work gains or loses impact |
| P3 | Explicitly deferred work (`--not-important`) | Someone takes it up again or new evidence changes its impact |

A board can have zero P0s. A high score, severity label, `--urgent`, waiting time or overdue status alone
cannot qualify a task. Use `--goal` for the purpose and `--why-important` for the particular commitment.
When an order service fails, record `--harm now` and a fact in `--why-urgent`. Use `harness task edit --harm none`
when service recovers. Possible exposure belongs under `--harm possible`.

For an irreversible deadline, give the latest safe start in `--critical-at` (an absolute ISO timestamp),
the closing time in `--due` and the consequence in `--why-urgent`. For example, if a filing portal closes
at 15:00 UTC and transmission takes thirty minutes, that fact justifies P0 from 14:30 until 15:00.
At 15:00 reassess what can still be saved. Any damage that continues needs its own fact.

### Decide the next action

Recompute the score as impact, cost of delay and dependencies change. Count the same impact once even if two paths
lead to the same blocker. Cap the wait bonus and use it only within a level. A task that waited four hours
cannot displace a new P0 on age alone. If urgent work is blocked, consider the smallest allowed prerequisite.

Use `harness task order <id> <id> --from <M-id>` to keep the human's relative order among named tasks
in the places they occupy. P0 goes first. Repeating the same facts should leave the same decision and
produce no duplicate notice. Check authorization, paused work, workspace conflicts and available capacity
before dispatch. See [global scheduling](../global-scheduler.md) for safe handover.

## Implementation

| Part | File | Symbols |
|---|---|---|
| Individual and dependency decisions | [priority.rs](../../rust/src/priority.rs) | `evaluate`, `contextual` |
| Priority history | [priority_ledger.rs](../../rust/src/priority_ledger.rs) | `reconcile` |
| Human order and changes | [order.rs](../../rust/src/order.rs) | `sort`, `state`, `moved` |
| Board and prompt | [brief.rs](../../rust/src/brief.rs) | `board`, `prompt_line_for` |
| Dispatch preview | [global_preview.rs](../../rust/src/global_preview.rs) | `rank` |
| Worker admission | [global_scheduler.rs](../../rust/src/global_scheduler.rs) | `select`, `victim` |
| Method | [priority.md](../../rust/data/playbooks/priority.md) | `harness board` |

Reassess all open tasks, including explicitly urgent ones. An old `important=true` can be a default.
Keep original records and human instructions. Flag uncertain calls for review. The local
`tasks/priority-history.json` records the initial assessment and subsequent level changes with the time,
rule version, source and reason. A different score at the same level needs no new entry.
Set `HARNESS_PRIORITY_LEGACY=1` for the previous grading rule. Keep the history for comparison.

## Evaluation

### Cases for replay

| Starting conditions | Expected decision |
|---|---|
| Ordinary deadline passes from 26 to 23 hours away, then eight days overdue | P2 throughout, overdue still visible |
| A blocked delivery gains and then loses an ordinary prerequisite | The prerequisite moves from P2 to P1 and back |
| A documented intervention is ready alongside an older P2 with one slot available | Start the intervention first |
| An intervention needs permission, or two prerequisites form a cycle | Show the reason and keep the affected work blocked |
| The human orders A before B, C becomes P0 | C goes first, A remains before B |
| A completed task and a paused task appear in an old inventory | Keep the completed task closed and the paused task paused |
| Evaluate the same inventory twice | Identical levels and no repeated changes |

### Acceptance criteria

Compare the first eligible task with an independent reviewer's choice on at least 20 held-out boards.
Target at least 90% agreement. Require every immediate intervention, approval boundary, applicable human order
and migration check to pass. Review the evidence behind every P0 and P1. A count of populated reason fields
cannot establish that the explanations are true.

The [earlier checks](https://github.com/Danceiny/harness/blob/52e333d7/docs/requirements/M1-priority.md#what-was-run)
covered the previous rule. Independent first-choice accuracy for the new rule remains to be measured.

## Open questions

Which real decisions disagree with the proposed order after review? Use the disagreements to calibrate scores
on a separate sample. Keep the acceptance boards independent.
