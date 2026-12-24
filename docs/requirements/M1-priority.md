# M1 · Priority: urgent × important

[简体中文](M1-priority.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#185](https://github.com/Danceiny/harness/issues/185) |
| Read against | `0491cb0`, 2026-12-24 |

**The board already puts harm above urgency, but only when somebody labels it, and nobody hears about it.**
Tasks sort by severity class, then P0–P3, then deadline. Importance is assumed, no reason is recorded, the human's
stated order has no place in the record, and a prompt never says that something more pressing is waiting.
[PR #254](https://github.com/Danceiny/harness/pull/254) proposes the missing parts. It is open as a draft.

## Requirement and scope

At any moment, whoever opens the board sees what comes first and why. A new message, a deadline or a reported harm
changes the order, and the next prompt says so.

Out of scope: how deeply the chosen task is verified ([M2](M2-verification-depth.md)), noticing that one task
eats the day ([M3](M3-no-tunnel-vision.md)), and what may interrupt the human.

## Design

### How it works today

- **Quadrant.** `priority` maps urgent × important to P0–P3. `is_urgent` takes the stated flag, else a deadline
  within 24 hours. Important is true unless the task was created with `--not-important`.
- **Severity.** A task may carry a class from the project's ladder, by default
  `incident > exposure > gate > hygiene`. Every class but the lowest needs a stated fact. A higher class sorts
  first whatever the quadrant: in a scratch repository an `incident` P1 stood above a P0 with no class.
- **Order.** `sort_key_in` compares class, quadrant, deadline, then age. Priorities are computed when read, so a
  deadline that comes near moves its task by itself. The queue offered at a stop uses the same order.
- **The gap.** The message "production is losing orders now" was logged and had to be triaged. The prompt line named
  only the task in hand, although a queued `incident` sat at the top of the board.
- The priority playbook asks for four sentences: happening, possible, the human's last order, next step.
  Nothing checks them.

### Target

Three facts join the task record: why it is urgent, why it is important, and whether harm is under way, possible or
neither. Harm under way needs its fact, as a severity class does. One comparison then decides the order:

| Rank | Key | Where it comes from |
|---|---|---|
| 1 | Harm under way | The stated fact, or the ladder's highest class |
| 2 | The human's order | The tasks the human named, first to last, with the message that said so |
| 3 | Severity, quadrant, deadline | As today |
| 4 | The task the human spoke of last | The triaged inbox |
| 5 | Age | As today |

The board shows the reason next to the priority and marks a claim that has none. When a message, a deadline or a
stated harm moves a task up, the next prompt names the task, its new place and the cause, once. If the
human's order holds back a task that became more pressing, the prompt says that instead of moving it.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Show a missing reason, do not refuse the task | Require a reason on creation | A forced field fills with filler. A visible gap is honest and cheap |
| The human's order is stored, only harm under way passes it | Let the score win again on the next prompt | Repeating an order because the tool forgot it is the failure this row exists for |
| The agent states harm after triage | Guess harm from the message text | A keyword match on "production" would reorder the board on a question |
| Tell the agent, keep the task in hand | Switch the task automatically | Dropping work half done needs the human's word (`harness task focus --from`) |

### Failure modes

- **Everything is urgent.** The fact and the reason are visible, and deadlines still separate equals.
- **A stale order from last week.** It shows who said it and when, and one command takes it back.
- **The order file cannot be read.** The board falls back to today's sort, and no hook fails.
- **The same move is announced every turn.** The last seen board is stored, so a move is reported once.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Quadrant, severity and the sort | [tasks.rs](../../rust/src/tasks.rs) | `is_urgent`, `priority`, `normalize_severity`, `sort_key_in` |
| The project's ladder | [config.rs](../../rust/src/config.rs) | `PriorityConfig`, `default_priority_ladder` |
| Board and prompt line | [brief.rs](../../rust/src/brief.rs) | `board`, `prompt_line_for` |
| Next task offered at a stop | [hooks.rs](../../rust/src/hooks.rs) | `next_in_queue` |
| Message triage | [inbox.rs](../../rust/src/inbox.rs) | `triage_scoped`, `KINDS` |
| The method | [priority.md](../../rust/data/playbooks/priority.md) | `harness board` |

### What is left

1. Record the two reasons and the harm. Done when the board names every open task whose claim has no reason, and
   an old record still loads.
2. Store the human's order. Done when an agent can record it only with the message that states it.
3. Announce moves. Done when each case below that expects a line gives exactly one, with a fixed clock.

All three are in PR #254. On merge this page needs a new reading.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| First pick agrees | Boards whose first task is the one a reviewer picks, over all replayed boards | 90% or more |
| Order kept | Later boards that respect the human's stated order, harm under way aside, over all such boards | 100% |
| Reasons given | Open tasks with a reason for each claim, over open tasks marked urgent or important | 80% or more after two weeks |
| Needless announcements | Move lines where no key changed, over all move lines | 0 |

### Cases

| Case | Expected |
|---|---|
| `incident` P1 with its fact, next to a P0 with no class | The incident is first. Holds today |
| Class `incident` without a fact | Refused, and the message asks for the fact. Holds today |
| A deadline goes from 26 to 23 hours away | P1 becomes P0, and the next prompt says so once |
| The human orders A before B, then C gets a higher class but only possible harm | A, B, then C is named as held back |
| The same, but C's harm is under way | C is first, and the prompt gives its fact |
| Negative: a message triaged as a question, no key changed | Same order, no line |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `cargo test --lib -- priority` (7 passed) and `-- severity` (9 passed). They
include `a_higher_severity_class_sorts_before_a_higher_quadrant` and
`a_deadline_makes_a_task_urgent_as_it_approaches`. The two behaviours above, the sort and the silent prompt, were
also seen with the built binary in a throwaway home. The code of PR #254 was read, not run.

### What this cannot show

No real board has been compared with a reviewer's choice, so there is no baseline for the first measure. A stated
reason can be wrong. The check sees that it is there, not that it is true.

## Open questions

- Should a missing reason ever hold a task open? Proposed: no.
- Does a change of time mode deserve its own announcement? Proposed: no, the deadline behind it already moves the task.
