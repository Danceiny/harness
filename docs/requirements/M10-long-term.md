# M10 · Long term over quick wins: debt and short-term support

[简体中文](M10-long-term.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#191](https://github.com/Danceiny/harness/issues/191) |
| Read against | `0491cb0`, 2026-12-24 |

**One kind of debt is tracked: a waived check with an expiry date. The rest is a promise in prose.** Even that one goes
quiet once its task is closed. A shortcut in the code, with its cost and its date, is on no list. The plan makes a debt
a task with a few more fields, tied to a label in the code, and puts it on the board when it is due.

## Requirement and scope

Taking a shortcut is allowed. Forgetting it is not. For each one it is recorded what was skipped, what it costs while it
stays, who repays it and what makes it due. A temporary arrangement has an end date and a way out.

Out of scope: debt nobody took on purpose, scoring the quality of a codebase, and deciding whether a shortcut was wise.

## Design

### How it works today

- The long-term playbook asks for principal, interest, trigger and owner, a label
  `TEMPORARY(<task>, until <YYYY-MM-DD>): <reason>` in the code, and a repayment task. No program reads the label.
- `harness dod waive` can carry an expiry date, a compensating control and a class. Expiry and control are optional.
  After the date the item fails again, and one follow-up task is created.
- The follow-up is created by the check, by closing and by the stop gate, for the task they look at. After a task is
  closed with a waiver, the date passes without a word unless somebody checks that task again.
- A repayment task with a due date is on the board and shows as overdue. It says nothing about the code it is about, and
  it can be closed while the shortcut is still there.
- A lesson that returned can become a check, proven on a bad and a good run. This stops a mistake, not a debt.

### Target

A debt is a task with one more block in its record:

| Field | Meaning |
|---|---|
| Principal | The proper work that was skipped |
| Interest | What it costs per week or per release, with a number or `unknown` |
| Owner | Who repays it |
| Trigger | A date, or a condition a command can test |
| Place | Path and the text of the label, not a line number |

1. **From code to record.** A label added in this change without a known task or date gets a note. Old labels are left
   alone.
2. **Due is visible.** When the date passes or the trigger command succeeds, the debt moves up on the board and is named
   in the brief.
3. **No silent extension.** A new date needs a reason. The first date and the number of extensions stay on the record.
4. **Closed means gone.** Repayment needs a commit, a passing run, and a tree without the label.
5. **Lost places are said.** If the file or the label is no longer found, the debt asks for a look. It does not close
   itself.

Expired waivers of closed tasks use the same path, so they are the first thing to fix.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| A debt is a task with extra fields | A new ledger with its own commands | Board, due date, owner, transfer and export exist for tasks |
| The label in the code names the task | A debt file in the repository | The next reader meets the label where it matters. A separate file drifts |
| Notes on new labels only | Scan the whole tree | Old labels would flood the first run and the note would be ignored |
| Take over the rules of the recheck clock from [#88](https://github.com/Danceiny/harness/issues/88) | Invent new ones | They are written and tested: no automatic renewal, the original start is kept, a restart makes no second task |

### Failure modes

- **Everything becomes a debt.** The number of open debts per project is shown. A list that only grows is itself a
  finding for `harness retro --hygiene`.
- **The date is moved again and again.** Extensions are counted. After the second one the human decides.
- **The label is deleted and the shortcut stays.** Closing still needs a passing run and a commit. A reviewer sees both.
- **The debt lives with one engineer.** Task records stay in that engineer's home. The label with its date is in the code,
  so another person still sees that something is due.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Waiver with expiry, control and class | [tasks.rs](../../rust/src/tasks.rs) | `dod_waive_with`, `waiver_expired`, `record_expired_waivers` |
| Overdue in words | [clock.rs](../../rust/src/clock.rs) | `Overdue`, `overdue by` |
| Promote a lesson only when the check is proven | [correct.rs](../../rust/src/correct.rs) | `prove_then_promote` |
| Findings on waivers and lessons that return | [retro.rs](../../rust/src/retro.rs) | `hygiene` |
| Recheck rules, as an experiment | [clock.py](../../experiments/rsi-014/clock.py) | `status_at` |
| The method and the label | [long-term.md](../../rust/data/playbooks/long-term.md) | `Repayment trigger`, `TEMPORARY(` |

### What is left

1. Look at expired waivers of closed tasks when the board or the brief is drawn. Done when the follow-up appears without
   anyone checking the old task.
2. Add the debt block to the task record. Done when a debt survives export and import.
3. Read labels in changed files and give the note.
4. Evaluate triggers, record extensions, and refuse to close while the label is in the tree.
5. Register the real shortcuts of this repository and work with the list for one release.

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
| Waiver until 15:00, task closed at 13:00, board read at 16:00 | The follow-up is on the board. Today: nothing |
| Waiver until 15:00, task still open, stop at 16:00 | The item fails and one follow-up exists |
| New label with a date but no such task | One note |
| Repayment is closed while the label is in the file | Refused, with the path |
| The file with the label was moved | The debt asks for a look |
| Second extension without a reason | Refused |
| A change with no label and no waiver | Nothing asked |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 13 unit tests about waivers passed, among them
`an_expired_waiver_reopens_its_item_and_leaves_one_followup`, as did 2 of `retro` on hygiene and both integration tests
of the recheck clock (`rsi_014`). In a scratch repository with the clock set 3 hours ahead, a closed task with an
expired waiver left nothing on the board or in the brief, and checking an open task created the follow-up. A repayment
task with a passed due date showed as overdue.

### What this cannot show

The recheck clock has only seen synthetic samples. A list of debts does not repay them, and no data yet says that a
visible due date changes what people do.

## Open questions

- Should `harness dod waive` require an expiry? Proposed: yes for classes above `hygiene`, because a waiver without a date
  never comes back.
