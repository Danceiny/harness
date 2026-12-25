# M10 · Long term over quick wins: debt and short-term support

[简体中文](M10-long-term.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#191](https://github.com/Danceiny/harness/issues/191) |
| Read against | `0ef0d28` with the change for #191, 2026-12-25 |

**What is left for later is a task with a cost, an owner, a date and a marker in the code. It is named when it is due, is
not put off in silence, and closes when a commit took the marker out.** Nobody has worked with the list for long enough
to say whether debts are repaid sooner.

## Requirement and scope

Taking a shortcut is allowed. Forgetting it is not. For each one it is recorded what was skipped, what it costs while it
stays, who repays it and what makes it due. A temporary arrangement has an end date and a way out.

Out of scope: debt nobody took on purpose, scoring the quality of a codebase, and deciding whether a shortcut was wise.

## Design

### How it works today

- `harness task debt "<what>" --cost … --in …` makes the task. `--owner` names who repays it, `--when` a command that
  passes once it is due.
- **From code to record.** The item `debt` stops a change that adds a `TODO`, `FIXME`, `HACK`, `XXX` or `TEMPORARY(` without an
  open task of this engineer or an issue. Older markers are left alone.
- **Due.** The board moves it up and the brief names it. A trigger runs where checks run, at most once an hour. Once it
  passes, the debt is due from that moment.
- **Put off.** A later date needs a reason, and the human's word from the second time. The first date stays.
- **Paid back.** The item `repaid` asks git which commit took the marker out, and the commit is kept with the closed task.
- **Lost.** `harness task debt` lists each one with its place. A marker that moved, or went with its file, reads `look again`.
- **Waivers.** `harness dod waive` can carry an expiry, a compensating control and a class. When one runs out the item fails
  again and one follow-up task exists, also when the task closed long ago: the board and the brief look.
- A lesson that returned can become a check, proven on a bad and a good run. This stops a mistake, not a debt.

### Target

The record is in place. What is missing is use: the real shortcuts of this repository on the list for one release, then the
numbers below.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| A debt is a task with extra fields | A new ledger with its own commands | Board, due date, owner, transfer and export exist for tasks |
| The label in the code names the task | A debt file in the repository | The next reader meets the label where it matters. A separate file drifts |
| The place is read from git each time | Store path and line | A stored place is wrong after the next edit. The marker carries the id |
| Triggers run with the checks | Run them when the board is read | Reading should not run commands, and a slow trigger would hold up every session |
| Notes on new labels only | Scan the whole tree | Old labels would flood the first run and the note would be ignored |
| Take over the rules of the recheck clock from [#88](https://github.com/Danceiny/harness/issues/88) | Invent new ones | They are written and tested: no automatic renewal, the original start is kept, a restart makes no second task |

### Failure modes

- **Everything becomes a debt.** `harness task debt` counts what is open. A list that only grows is itself a
  finding for `harness retro --hygiene`.
- **The date is moved again and again.** Extensions are counted. From the second one the human decides.
- **The label is deleted and the shortcut stays.** Closing still needs a passing run and a commit. A reviewer sees both.
- **The trigger is wrong.** A command that cannot start or takes over 10 seconds counts as "not yet". The date still holds.
- **A task arrives from another home.** Its trigger is shown and not run.
- **The word TODO in an ordinary comment** is taken for a marker. An issue number or other wording settles it.
- **The debt lives with one engineer.** Task records stay in that engineer's home. The label with its date is in the code,
  so another person still sees that something is due.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The record, triggers, dates, places | [debt.rs](../../rust/src/debt.rs) | `Debt`, `check_triggers`, `redate`, `judge` |
| New markers without an owner | [fundamentals.rs](../../rust/src/fundamentals.rs) | `unowned`, `nobody` |
| Waiver with expiry, control and class | [tasks.rs](../../rust/src/tasks.rs) | `dod_waive_with`, `waiver_expired`, `record_expired_waivers`, `recheck_closed_waivers` |
| Overdue in words | [clock.rs](../../rust/src/clock.rs) | `Overdue`, `overdue by` |
| Promote a lesson only when the check is proven | [correct.rs](../../rust/src/correct.rs) | `prove_then_promote` |
| Findings on waivers and lessons that return | [retro.rs](../../rust/src/retro.rs) | `hygiene` |
| Recheck rules, as an experiment | [clock.py](../../experiments/rsi-014/clock.py) | `status_at` |
| The method and the label | [long-term.md](../../rust/data/playbooks/long-term.md) | `Repayment trigger`, `TEMPORARY(` |

### What is left

1. Register the real shortcuts of this repository and work with the list for one release.
2. A debt list that only grows becomes a finding of `harness retro --hygiene`.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Unregistered shortcuts | New labels without a known task and date, over all new labels in merged changes | 10% or less |
| Seen when due | Debts named on the board within a day of being due, over all debts that came due | 100% |
| Repaid | Debts closed with the label gone, over all debts that came due in the period | Reported, no target at first |
| Extensions | Mean number of extensions per closed debt | Reported |

### Cases

| Case | Expected |
|---|---|
| Waiver until 15:00, task closed at 13:00, board read at 16:00 | The follow-up is on the board, once |
| Waiver until 15:00, task still open, stop at 16:00 | The item fails and one follow-up exists |
| New label with a date but no such task | The item `debt` fails and names it |
| Repayment is closed while the label is in the file | Refused, with the path |
| The file with the label was moved | The debt asks for a look |
| Second extension without the human's word | Refused |
| The marker is gone, not yet committed | Not paid back yet |
| The trigger passes before the date | Due from then on |
| A change with no label and no waiver | Nothing asked |

### What was run

On 2026-12-25, on Linux: the cases above run through the real binary in `rust/tests/debt.rs`, with the clock moved, or as unit
tests of `fundamentals` and `tasks`. A search of this repository's history found no comment that left work for later without
an owner: the few lines with the word were examples in tests, or prose that says TODO. So nothing real was registered.

### What this cannot show

The recheck clock has only seen synthetic samples. A list of debts does not repay them, and no data yet says that a
visible due date changes what people do.

## Open questions

- Should `harness dod waive` require an expiry? Proposed: yes for classes above `hygiene`, because a waiver without a date
  never comes back.
