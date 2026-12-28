# A9 · A strong sense of time

[简体中文](A9-time-sense.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#195](https://github.com/Danceiny/harness/issues/195), [#271](https://github.com/Danceiny/harness/issues/271) |
| Read against | `f3548a0` with #195, 2026-12-26; a gate in parts timed 2026-12-28 |

**The mode now sets three limits that harness keeps itself: background lanes, waiting for a human, and time for further
checks.** A project can change them. When a wait runs out the next hook says so, and no answer is never a yes. Whether the
limits help has not been measured in real work.

## Requirement and scope

The same task is worked differently with one hour left than with a day. The mode sets numbers that harness itself applies:
lanes, waiting and time for checks. Little time never means less than the least checks and never means an approval.

The least checks belong to the risk class in [M2](M2-verification-depth.md#target). Out of scope: starting the lanes
([A8](A8-front-desk.md)) and noticing a detour ([M3](M3-no-tunnel-vision.md)).

## Design

### How it works today

`mode_for` turns the time left into a mode: overdue, blitz (up to 1 hour), sprint (4 hours), standard (24 hours), deep, and
open without a deadline. Every prompt carries the time and what is left; a change of mode is announced once, with its limits.
A moved deadline changes the mode at once.

One table holds the limits. `[time.<mode>]` in the project file changes them; more lanes or less time for checks than was
accepted waits for the human's yes.

| Mode | Lanes at most | Wait for a human | Further checks at most |
|---|---|---|---|
| Overdue | 3 | 0 | 0 |
| Blitz | 3 | 0 | 15 min |
| Sprint | 3 | 15 min | 45 min |
| Standard | 3 | 2 h | 3 h |
| Deep | 4 | 8 h | 8 h |
| Open | 2 | 2 h | 3 h |

- **Lanes.** The lower of this number and what the project, the engineer and the machine allow. A held lane names what
  held it.
- **Waiting.** The clock starts when the human is asked. When it runs out, the next prompt or tool call says so once: take a
  route that can be undone and withdraw the request, which tells the human, or block the task, and the request stays.
  `harness auth wait` returns to an agent at the limit, whatever it asked for.
- **Presence.** If the human was last heard more than 2 hours ago, the refusal says not to wait at all.
- **Checks.** What a change owes always runs, and runs first. A project marks a check of its own as `further = true`; those
  stop at 30% of the time left or at the limit above, whichever is lower. The rest is listed as `NOT RUN` in the
  verdict, at the close and in the message to the human.
- **Too little time for the least.** If the checks that are owed usually take longer than what is left, the human hears it
  once per deadline: cut scope or move the deadline. A gate in parts is timed by the parts this tree leaves to run,
  chosen as the gate chooses them (`gate_due`): nothing when it passed here as a whole, those parts when some are left,
  the whole command when all are.
- **The score** of `harness economics score` reads the spans of the same modes.

### Target

As built. What is missing is evidence from real work.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Overdue leaves no time for further checks | 15 minutes, as first proposed | 30% of nothing is nothing, and a task that is late should not gain time by being late |
| A project says which of its checks can be left out | Harness picks | Every check was accepted as owed. Unmarked, it stays so |
| Numbers in code, a table in the project file to change them | Leave them in the playbook | The playbook and the clock already say it twice. Only the clock's numbers are tested |
| Overtime leads to an undoable route or a block | Approve after a timeout | The human's silence is not consent |
| The agent says that an undoable route exists | Harness decides that | A hook cannot know the alternatives. The withdrawal is recorded with its reason |
| Check at the next hook | A background timer | Harness runs no service. A hook that comes late only makes the note late |

### Failure modes

- **The agent ignores the note.** The stop gate still holds a task whose request is open, until it is withdrawn or the task
  is blocked.
- **The deadline is moved to gain time.** The change is in the task's history, and the mode follows it openly.
- **The session sleeps through the end of a wait.** The first hook afterwards reports it, with the true age.
- **The machine clock jumps.** Times are absolute. A jump can change the mode once; no approval depends on it.
- **A project sets silly numbers.** The least checks and the rule on approvals do not depend on this table.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Modes, limits, guidance, presence | [clock.rs](../../rust/src/clock.rs) | `mode_for`, `limits`, `checks_cap`, `presence` |
| The project's numbers | [config.rs](../../rust/src/config.rs), [contract.rs](../../rust/src/contract.rs) | `TimeLimits`, `limits_of` |
| The end of a wait | [waits.rs](../../rust/src/waits.rs) | `advice`, `left`, `ran_out` |
| Waiting for an answer | [auth.rs](../../rust/src/auth.rs) | `wait`, `withdraw` |
| Further checks | [tasks.rs](../../rust/src/tasks.rs) | `further_item`, `least_over`, `gate_due` |
| Time in every prompt | [brief.rs](../../rust/src/brief.rs) | `prompt_line_for`, `announce_mode` |
| The score | [economics.rs](../../rust/src/economics.rs) | `mode_wall_budget`, `clock_ok` |
| The method | [time-sense.md](../../rust/data/playbooks/time-sense.md) | `harness clock` |

### What is left

1. The measures below from real tasks. Done when overlong waits and late warnings of a month are on this page.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Overlong waits | Waits longer than the budget with no note, over all waits | 0 |
| Approvals by timeout | Irreversible commands run without a yes | 0 |
| Late warnings | Overdue tasks whose human was first told after the deadline, over all overdue tasks | 10% or less |
| Estimate | Actual over planned time per closed task, median and p90 | Reported first, no target |

### Cases

| Case | Expected |
|---|---|
| Clock moved from 25 h to 0 left in steps | Deep, standard, sprint, blitz, overdue; one announcement each |
| Sprint, request 16 minutes old, an undoable route exists | One note. The route is taken, the request withdrawn, the human told |
| The same without such a route | The task is blocked, the request stays pending |
| Standard, the human silent for 3 hours | The undoable route at once, no two-hour wait |
| Blitz, high-class change, least checks take 20 minutes | They all run, although the limit is 15 |
| Negative: no deadline | Open mode, no mode announcement |

### What was run

On 2026-12-26 on Linux, through the real binary with a pinned clock ([time_limits.rs](../../rust/tests/time_limits.rs)): all
the cases above, the first one twice with the same output, and a deadline moved in both directions. Also a project's own
numbers, a check that was to become optional without a yes, and one at the level a high-risk change owes.

On 2026-12-28 on Linux, `a_gate_in_parts_is_timed_by_the_parts_this_tree_leaves_to_run` (same file) gives a gate two
parts, one taking 2 s and one none, and lets the slow one learn its time alone. With 1 s left, a tree where only the
fast part is left to run brings no warning, though the whole gate would take 2 s; a tree where only the slow part is
left brings the warning with 2 s. Run against the code before this change, the last step fails: no warning was given
for any gate in parts. `make verify` passed with every Rust test.

### What this cannot show

No session has been measured with and without the limits, so nothing shows that they help. No agent was watched taking
the undoable route after the note. An experiment on when to put
off work ([RSI-016](../../experiments/rsi-016/README.md)) used synthetic data only and ended by keeping the old policy.

## Open questions

- Are three lanes right for blitz? The playbook says to run everything independent in parallel, but starting a lane takes
  time as well. Proposed: measure the start first.
