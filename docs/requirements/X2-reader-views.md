# X2 · One report per reader

[简体中文](X2-reader-views.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#192](https://github.com/Danceiny/harness/issues/192) |
| Read against | `0491cb0`, 2026-12-24 |

**Harness can shape a report for eight kinds of reader, but only when the agent asks for one.** It does not know who
reads the final message, so the stop gate judges every message by the same limits. The plan is a default reader in
the engineer's settings, an override per task, and a gate that judges by that reader and says so.

## Requirement and scope

One piece of work is told differently to an engineer, an architect, someone who answers for quality, a manager,
product, design, and the business. The facts stay the same; the choice, order and length differ.

Out of scope: the pyramid itself (X1), and market material, which has its own issue
([#36](https://github.com/Danceiny/harness/issues/36)).

## Design

### How it works today

- `AUDIENCES` holds eight readers: programmer, architect, quality, lead, product-logic, product-design, visual,
  business. Each has a need, a budget (600 units for a lead, 2400 for a programmer) and three or four sections.
- `harness report --for lead` prints that shape with the facts on record: task, items with their verdicts, recent
  runs, size of the change. It writes no report, and it does not list the task's open asks.
- `harness report lint <file> --for lead` applies that reader's total budget. The opening, paragraph and bold limits
  stay the engineer's.
- The session text tells the agent to choose a reader. Nothing checks that it did. `report_problems` calls `lint`
  without a budget, so the gate never uses a reader's.

### Target

1. The engineer's settings name a default reader. A task or a message may name another.
2. The stop gate uses that reader's budget, checks that the parts the reader needs are there, and names the reader in
   its refusal.
3. One command prepares several views from one task record. Harness supplies the same facts to each; the agent writes
   the sentences.
4. With no reader named, everything behaves as today.

A part is recognised by the section names the skeleton gives, in either language. For a lead that means an ask, or an
explicit "none".

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The human or the task names the reader | Guess it from the conversation | A wrong guess gives a manager a file list. A default is right most of the time and easy to correct |
| Facts from the record, sentences from the agent | Generate the prose in harness | Harness drives no model. A template with facts keeps numbers equal across views |
| Extend `harness report` | A new report entity | A report is a view of the task record. Storing it would create a second truth |

### Failure modes

- **The wrong reader is set.** The refusal names the reader, so the mistake is visible in one round.
- **Section names without content.** A heading with an empty line under it must not count as present.
- **Views that disagree.** Two texts written by hand can drift. The check compares numbers and evidence ids, not
  meaning.
- **A short reply to a manager.** Messages under 800 units skip the shape check today, while a lead's budget is 600.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Readers, their budgets and other names for them | [report.rs](../../rust/src/report.rs) | `AUDIENCES`, `ALIASES`, `audience` |
| Skeleton with the facts on record | [report.rs](../../rust/src/report.rs) | `skeleton`, `Facts` |
| Command, with a reader's budget for the check | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_report`, `report_facts` |
| Gate that has no reader yet | [hooks.rs](../../rust/src/hooks.rs) | `report_problems` |
| Method per reader | [expression.md](../../rust/data/playbooks/expression.md) | `harness report --for <audience>` |

### What is left

All of it is in [#192](https://github.com/Danceiny/harness/issues/192).

1. A default reader in the settings and an override. Done when an unset reader leaves today's output unchanged.
2. The gate judges by reader. Done when the same 700-unit text is refused for a lead and passes for a programmer, and
   the refusal says for whom.
3. A check for missing parts. Done when a report to a lead without an ask, or "none", is named as incomplete.
4. Open asks among the facts, and at least three views from one record with equal facts.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Right reader | Messages whose reader the human did not correct, over messages with a reader set | 95% or more |
| Same facts | Numbers, evidence ids and open items equal across views, over all of them in the record | 100% |
| Missing parts caught | Reports with a removed part that are named, over reports with a removed part | 100% on fixtures |
| Questions back | Follow-up questions the record already answered, per report | Falls against a baseline |

### Cases

| Case | Expected |
|---|---|
| A 700-unit report for a lead | Refused: the budget is 600, reader named |
| The same text for a programmer | Passes the length check |
| A lead's report with no decision requested and no "none" | Refused, naming the missing part |
| One finished task, views for lead, quality and programmer | Same outcome, same run ids, same open items |
| No reader set anywhere | Output identical to today's |
| An unknown reader | Refused with the list of known ones |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 31 tests selected by `report::` passed, including
`every_audience_gets_a_skeleton_with_its_reader_budget_and_shape` and
`the_skeleton_carries_the_facts_on_record_for_the_task`. With the real binary, a text of 686 units passed
the check with no reader, failed it for a lead (budget 600) and passed for a programmer. The gate-by-reader cases were
not run: that part is not built.

### What this cannot show

No reader of any of the eight kinds has judged a report. The budgets are choices, not measurements.

## Open questions

- Where does an override live: on the task, or in a line of the message? Proposed: the task, because it survives a
  change of session.
