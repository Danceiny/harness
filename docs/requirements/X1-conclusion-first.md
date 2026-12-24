# X1 · Conclusion first, short, key points marked

[简体中文](X1-conclusion-first.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#192](https://github.com/Danceiny/harness/issues/192), [#196](https://github.com/Danceiny/harness/issues/196) |
| Read against | `0491cb0`, 2026-12-24 |

**A long final message that hides its conclusion is sent back at the stop, by a mechanical check.** The check reads
shape: length of the opening, length of paragraphs, total length, number of bold points, unexplained ids. It cannot
tell whether the first sentence really is the conclusion. The limits are one setting per engineer, not the reader's
own; that part belongs to [X2](X2-reader-views.md).

## Requirement and scope

A person who reads only the first lines must know the outcome. Below it comes one idea per paragraph, and a few key
points stand out. The [benchmark case](../case-hotel-benefits.md) shows the need (row 12): the human understood
nothing of a message built from internal numbers, and one test report reached 220 kB.

Out of scope: who the reader is (X2), and whether a claim of done is true (A11).

## Design

### How it works today

- `stop` judges shape last. Open items, untriaged messages and unsupported claims come first, so an agent fixes the
  work before the wording.
- A message up to 800 display units (`lint_over_chars`; a Chinese character counts two) is checked only for ids
  nobody explained, such as a bare ticket number.
- A longer message gets the full `lint`: opening of at most 200 units, no opening that ends in a colon, no hedging in
  it ("probably", "基本完成"), paragraphs of at most 600, 6000 in all, one to five bold points. Lists, tables and
  quotes count only toward the total. Code fences are left out.
- A failed message is refused at every stop. After three refusals with no work in between the fourth stop passes, the
  human is notified, and an active task becomes stalled.
- `harness report lint <file>` runs the full check on any text, however short.

### Target

What must stay true:

1. The gate and the command use one function, so a draft that passes the command passes the gate's shape check.
2. No model is called. The check stays in the milliseconds a hook has.
3. A repeated failure ends in front of the human, never in a loop and never as a silent pass.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Check shape with rules | Let a model grade the writing | A hook must be fast, repeatable and explainable. A grade nobody can reproduce starts arguments |
| Judge every stop | One refusal, then a free pass | With a free pass, sending the same text twice is enough. The stall rule is the way out |
| Leave short answers alone | Lint everything | A two-line reply needs no bold point. Only a name for an id still matters |

### Failure modes

- **Good shape, empty content.** A smooth opening that says nothing passes. Only a reader can see that.
- **A short story passes.** One paragraph of narration under 800 units is not checked for its opening.
- **The tool does not send the final message.** The check has nothing to read and stays silent.
- **A false alarm on a number.** The id check is a pattern. It asks for a name, and the agent can add one.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Shape check, opening, width, id check | [report.rs](../../rust/src/report.rs) | `lint`, `lead_of`, `width`, `identifier_problems` |
| Gate at the stop | [hooks.rs](../../rust/src/hooks.rs) | `report_problems`, `report-shape`, `refuse_stop` |
| Limits | [config.rs](../../rust/src/config.rs) | `ReportConfig`, `lint_over_chars`, `lead_max_chars` |
| Command | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_report` |
| Rule loaded into every session | [contract.md](../../rust/data/contract.md) | `harness report --for <audience>` |
| Method | [expression.md](../../rust/data/playbooks/expression.md) | `harness report lint` |

### What is left

1. Confirm in live sessions which tools hand the final message to the stop hook. Done when the record required by
   [#196](https://github.com/Danceiny/harness/issues/196) says so for each version tried.
2. Take the limits from the reader. Done when [#192](https://github.com/Danceiny/harness/issues/192) closes.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Sent back for shape | Stops refused as `report-shape`, over stops with a message above the limit | No target. A trend to watch |
| Fixed at the first rewrite | Refused messages whose next version passes, over refused messages | 80% or more |
| Reader finds the outcome | Readers who state the outcome after three lines, over readers asked | 9 of 10 |
| False alarms | Refusals a reviewer calls wrong, over refusals reviewed | 5% or less |

### Cases

| Case | Expected |
|---|---|
| 1000 units of narration in one paragraph, nothing bold | Refused, naming the long opening and the missing key point |
| The same text rewritten: short opening, one bold point, short layers | Passes |
| A 160-unit narration, nothing bold | Passes the gate; `harness report lint` refuses it |
| A short answer with a bare interface number | Refused, asking for the name |
| The same number after its name, in parentheses | Passes |
| Stop payload without a message | Passes; nothing was judged |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 31 tests selected by `report::`, the 103 selected by `hooks::` and
`golden_report` passed. Among them, `a_long_final_message_that_buries_the_conclusion_is_sent_back_every_time` covers
the refusals and the stall, and `short_answers_skip_layout_checks` the short path. The first, third and last case were
also seen with the real binary in a scratch home. There the long narration was refused three times, then passed.

### What this cannot show

No reader has been timed or asked. The tests prove that the rules fire, not that people understand more. The refusals
were driven through the hook command, not by a model that then rewrote its text.

## Open questions

- Should the opening of a short answer be checked too? Proposed: no, until readers complain about short answers.
