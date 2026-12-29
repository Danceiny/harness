# X2 · One report per reader

[简体中文](X2-reader-views.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#192](https://github.com/Danceiny/harness/issues/192) |
| Read against | `138a558` with this change, 2026-12-25 |

**A report is judged for the reader somebody named, and a refusal says whose measure was used.** The engineer's settings
name the usual reader; a task or a single message can name another. The check covers that reader's length and what they
cannot do without. It reads words, not sense: it sees that a manager's report speaks of a decision, not that it is the
right one. Nobody named: every check is what it was.

## Requirement and scope

One piece of work is told differently to an engineer, an architect, someone who answers for quality, a manager,
product, design, and the business. The facts stay the same; the choice, order and length differ.

Out of scope: the pyramid itself (X1), and market material, which has its own issue
([#36](https://github.com/Danceiny/harness/issues/36)).

## Design

### How it works

- `AUDIENCES` holds eight readers: programmer, architect, quality, lead, product-logic, product-design, visual,
  business. Each has a need, a budget (600 units for a lead, 2400 for a programmer) and three or four sections.
- **Who reads it.** `[report] audience` in `engineer.toml` is the usual reader. `harness task new --for quality` or
  `harness task edit --for quality` names another for one task, `--for any` nobody. A message whose first line is
  `For: quality` (or `读者：quality`) is judged for that reader alone. Nothing is guessed from the conversation.
- Long-form checks start above half the reader budget or `lint_over_chars`, whichever is lower (over 300 units for a lead). When `advisory_reply_style` is on, a default reader's missing section alone does not block an ordinary reply. Explicit report lint still requires it.
- **What they need.** Each reader has one or two sections they cannot do without. The words of the section count, in
  English and Chinese, not only its title. A title with nothing under it does not. "Nothing is needed from you" is an
  answer for a lead.
- **Several versions.** `harness report --for lead,quality,programmer` prints a shape for each and one set of facts,
  with what still waits for an answer. The agent writes the sentences. `harness report lint` with several files judges
  each for its reader, compares numbers, asks that each names the open items, and looks up every run they cite.

| Reader | Not complete without |
|---|---|
| programmer | Proof |
| architect | Trade-offs |
| quality | Coverage; failure and rollback |
| lead | Ask |
| product-logic | Open decisions |
| product-design | Deviations |
| visual | Differences |
| business | Impact; next |

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The human or the task names the reader | Guess it from the conversation | A wrong guess gives a manager a file list. A default is right most of the time and easy to correct |
| Facts from the record, sentences from the agent | Generate the prose in harness | Harness drives no model. A template with facts keeps numbers equal across views |
| Look for the words of a section | Demand its exact title | A short message to a manager needs no headings |
| The override is on the task, or in the message's first line | In the session | The task survives a change of session; the first line is visible to whoever reads it |
| Extend `harness report` | A new report entity | A report is a view of the task record. Storing it would create a second truth |

### Failure modes

- **The wrong reader is set.** The refusal names the reader, so the mistake is visible in one round.
- **Words without an answer.** "The decision was hard" passes for a lead. Only the reader can tell.
- **The agent names an easier reader.** It can, on the task or in the message. Both are visible, and neither asks a human.
- **Views that disagree.** The check compares numbers that count the same word, ids of open items and ids of runs. Two
  texts that contradict each other in words pass. A number that counts something else under the same word is flagged,
  and naming it more exactly settles it.
- **An unknown reader.** The command refuses it with the list. In the settings it judges nothing, and
  `harness doctor` says so: a typing mistake must not hold every turn.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Readers, their budgets and other names for them | [report.rs](../../rust/src/report.rs) | `AUDIENCES`, `ALIASES`, `audience` |
| Who reads it, what they need, versions compared | [readers.rs](../../rust/src/readers.rs) | `of`, `addressed`, `lint`, `compare` |
| Skeletons with the facts on record | [report.rs](../../rust/src/report.rs) | `skeletons`, `Facts` |
| Command | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_report`, `report_lint`, `report_facts` |
| Gate | [hooks.rs](../../rust/src/hooks.rs) | `review_reply` |
| Method per reader | [expression.md](../../rust/data/playbooks/expression.md) | `harness report --for <audience>` |

### What is left

Nothing that [#192](https://github.com/Danceiny/harness/issues/192) asked for. Whether real readers of each kind find
what they need has not been measured.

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

On 2026-12-25 on Linux, through the real binary in scratch homes ([readers.rs](../../rust/tests/readers.rs)): every
case in the table except the finished task, which was run with one item open. The stop hook was called with a payload
as Claude Code sends it, not from a live session.

### What this cannot show

No reader of any of the eight kinds has judged a report. The budgets are choices, not measurements.

## Open questions

- Should the reader be asked for when a repository is adopted? Proposed: no, until somebody sets one and keeps it.
