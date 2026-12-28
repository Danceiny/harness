# M1 · Priority: urgent × important

[简体中文](M1-priority.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#185](https://github.com/Danceiny/harness/issues/185) |
| Read against | `d77bcd5`, 2026-12-28 |

**The board says what comes first and why, and the next prompt says what moved.** Harm under way goes first, then the
order the human stated, then severity, quadrant and deadline. A claim without a reason is named on the board, and
nothing stops the task for it. How often the first pick is the right one has not been measured.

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
- **What the stated order does.** It puts the tasks the human named in that order *in the places those tasks
  hold on the board* (`docs/concepts.md`), not ahead of everything. A task they did not name keeps the place
  its own key gives it, so a higher class on an unnamed task still takes first place. Only harm under way
  leaves the stated order: a named task whose harm is under way goes to the front of the board.
- **Reasons, harm and the human's order.** `--why-urgent`, `--why-important` and `--harm` are kept in the task record, and
  `harness task order` keeps the order with the message that stated it. The prompt names a task that moved up, once.
- The priority playbook asks for four sentences: happening, possible, the human's last order, next step.
  Nothing checks them.

### Target

This is what the code does since #185, apart from the measures below. Three facts join the task record: why it is urgent, why it is important, and whether harm is under way, possible or
neither. Harm under way needs its fact, as a severity class does. One comparison then decides the order:

| Rank | Key | Where it comes from |
|---|---|---|
| 1 | Harm under way | The stated fact, or the ladder's highest class |
| 2 | The human's order | The tasks the human named, first to last, in the places those tasks hold on the board, with the message that said so. Only harm under way leaves it |
| 3 | Severity, quadrant, deadline | As today |
| 4 | The task the human spoke of last | The triaged inbox |
| 5 | Age | As today |

The board shows the reason next to the priority and marks a claim that has none. When a message, a deadline or a
stated harm **moves a task up**, the next prompt names the task, its new place and the cause, once; a key that
changes without moving the task is not announced, because the board shows it either way. If the
human's order holds back a task that became more pressing, the prompt says that instead of moving it — and only
when that order is what holds it: the board is compared with the board the sort alone would give, so a task kept
down by an outage ahead of it is not blamed on the human.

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
| The order, and what moved | [order.rs](../../rust/src/order.rs) | `sort`, `state`, `moved` |
| The method | [priority.md](../../rust/data/playbooks/priority.md) | `harness board` |

### What is left

1. Measure the first pick. Done when replayed boards have been compared with a reviewer's choice.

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
| A deadline goes from 26 to 23 hours away, with a task ahead of it | P1 becomes P0, it moves up, and the next prompt says so once. Holds today |
| The same crossing with nothing ahead to pass | The quadrant changes and nothing is said: `moved` reports what moved. Holds today |
| The human orders A before B, then C — which they did not name — gets a higher class but only possible harm | C takes first place on its class, A and B keep the order they were given in the places they hold, and the prompt says C moved up. Holds today |
| The same, but C's harm is under way | C is first, and the prompt gives its fact. Holds today |
| The human's order puts a named task one place behind where its own key would | When that task becomes more pressing the prompt names the order that holds it. Holds today |
| Negative: a named task becomes more pressing but something else is ahead of it | No line blames the human's order. **Was wrong before this page's last reading**: the order was named whenever a named task's quadrant improved, whether or not the order was what held it |
| Negative: a message triaged as a question, no key changed | Same order, no line. Holds today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `cargo test --lib -- priority` (7 passed) and `-- severity` (9 passed). They
include `a_higher_severity_class_sorts_before_a_higher_quadrant` and
`a_deadline_makes_a_task_urgent_as_it_approaches`. The two behaviours above, the sort and the silent prompt, were
also seen with the built binary in a throwaway home. With #185 the tests of `order.rs` and the
`why` tests of the task commands passed as well.

On 2026-12-28, at `d77bcd5` on Linux (4 cores): every case of the table above is now a test of `order.rs`, run by
`make verify` — `a_deadline_that_comes_near_is_said_once`, `a_quadrant_that_moves_no_task_is_not_announced`,
`a_higher_class_on_a_task_the_human_did_not_name_takes_its_own_place`,
`harm_under_way_is_first_and_the_prompt_gives_its_fact`,
`the_order_is_named_only_when_it_actually_holds_a_task_back` and `a_question_moves_nothing_and_says_nothing`.
Rows three to six of the old table had never been run: two of them stated an outcome the product does not and
should not give (see the open questions), and one found the false blame fixed here. The negative probe for that
fix failed before the change and passed after it, with only the one predicate moved: `E-20261228-61528e`
FAIL(101), then `E-20261228-4e8303` PASS. The gate: `E-20261228-eaef3d` PASS,
`unit tests: 1977 of 1977; parts: 113, 0 failed`, against `E-20261228-4999b8` PASS,
`unit tests: 1971 of 1971; parts: 113, 0 failed`, on the commit this was read against.
One earlier run of the same gate on that commit, `E-20261228-3718ba`, was red on
`upkeep::tests::a_look_that_ran_out_of_time_is_not_counted_as_the_days_look`, which touches nothing here and
passed 10 times out of 10 on its own (`E-20261228-7b4a4f`): that test is about what a look does when its budget
runs out under contention (issue #371), and the full gate is where the contention is.

### What this cannot show

No real board has been compared with a reviewer's choice, so there is no baseline for the first measure. A stated
reason can be wrong. The check sees that it is there, not that it is true.

This page's last reading does not claim any of the following. It does not claim that M1 is nearer to **built**:
nothing yet makes an agent state a reason or a harm, so the row stays partial for the reason the brief's legend
gives. It does not claim the "needless announcements" measure is now 0 — one false line was removed, from one
cause, and no line count was taken from a real session. It does not claim the held-back line fires for every way
a task can become more pressing: it still fires only on a quadrant that improves, not on a severity class that
rises, and that gap is untested either way. It does not claim the prompt reports every move: `hooks.rs` keeps
three move lines and the rest are dropped after the board has already been recorded as seen, so a fourth move is
never reported. None of the cases above was replayed through the real binary this time; they were run as tests of
`order.rs` against its scratch homes.

## Open questions

- Should a missing reason ever hold a task open? Proposed: no.
- Does a change of time mode deserve its own announcement? Proposed: no, the deadline behind it already moves the task.
- **Two of this page's cases disagreed with the code, and the page was changed, not the sort.** The owner may
  overturn either reading. (a) A stated order was written here as putting the named tasks ahead of everything
  else; the code, `docs/concepts.md` and `order.rs` all put them in the places they hold on the board, so the
  case was corrected to the code. (b) A quadrant crossing was written here as always announced; `moved` announces
  what moved, so a task already at the top is silent. If either was meant the other way, it is a change to the
  sort or to the prompt, not to this page.
- Should the held-back line also fire when a severity class rises, not only a quadrant? Proposed: yes, but it was
  left out of the reading that found the false blame, so it is neither built nor tested.
