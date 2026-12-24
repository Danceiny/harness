# A9 · A strong sense of time

[简体中文](A9-time-sense.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#195](https://github.com/Danceiny/harness/issues/195), [#271](https://github.com/Danceiny/harness/issues/271) |
| Read against | `0491cb0`, 2026-12-24 |

**The agent always knows what time it is, but the clock never stops it.** Every prompt carries the time, what is left and
a mode. How long to wait for a human is a number harness puts into its text. The number of background lanes is a number
that holds ([A8](A8-front-desk.md)). The depth of checking is a sentence. Nothing happens when a wait runs out.

## Requirement and scope

The same task is worked differently with one hour left than with a day. The mode sets numbers that harness itself applies:
lanes, waiting and time for checks. Little time never means less than the least checks and never means an approval.

The least checks belong to the risk class in [M2](M2-verification-depth.md#target). Out of scope: starting the lanes
([A8](A8-front-desk.md)) and noticing a detour ([M3](M3-no-tunnel-vision.md)).

## Design

### How it works today

- `mode_for` turns the time left into a mode: overdue, blitz (up to 1 hour), sprint (4 hours), standard (24 hours), deep,
  and open without a deadline. The prompt hook prints it, with guidance when it changes.
- `wait_budget` holds real numbers: 0, 0, 15 minutes, 2 hours, 8 hours, and 2 hours for open. The clock prints them, and a
  refused irreversible command puts the number into the suggested `harness auth wait … --timeout`.
- When that wait ends, the command returns with the request still pending. Nobody is told, and no later hook looks at its age.
- `presence` says whether the human wrote in the last 15 minutes, in the last 2 hours, or neither. It decides whether
  the agent tool may show its own permission prompt. It does not change the wait.
- The score of `harness economics score` now compares reachable wall clock with `deadline − created` — the time the
  task was given — instead of picking a budget from the time left (#271). A closed task is judged at its close moment,
  so its score no longer moves; a three-day task in its last half hour scores as on time. See
  [economics](../economics.md#clock-rule-the-budget-is-the-deadline-not-the-time-left-271).

### Target

One table, in one place, read by every part that needs a limit. A project may change the numbers:

| Mode | Lanes at most (proposed) | Wait for a human (as today) | Further checks at most (proposed) |
|---|---|---|---|
| Overdue | 3 | 0 | 15 min |
| Blitz | 3 | 0 | 15 min |
| Sprint | 3 | 15 min | 45 min |
| Standard | 3 | 2 h | 3 h |
| Deep | 4 | 8 h | 8 h |
| Open | 2 | 2 h | 3 h |

- **Lanes.** The lower of this number and what the machine allows. A held lane names which of the two held it.
- **Waiting.** The clock starts when the request is filed. When it runs out, the next hook says so once. With a route
  that can be undone, the agent takes it, withdraws the request and the human is notified. Without one, the task is
  blocked and the request stays. A timeout is never a yes.
- **Presence.** If the human was last heard more than 2 hours ago, the agent does not sit out the wait: it takes the undoable
  route at once. The request stays open for the budget.
- **Checks.** The least checks of the risk class always run. Further checks stop at 30% of the time left or at the limit
  above, whichever is lower, and the rest is listed as not run.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Numbers in code, a table in the project file to change them | Leave them in the playbook | The playbook and the clock already say it twice. Only the clock's numbers are tested |
| Overtime leads to an undoable route or a block | Approve after a timeout | The human's silence is not consent |
| The agent says that an undoable route exists | Harness decides that | A hook cannot know the alternatives. The withdrawal is recorded with its reason |
| Check at the next hook | A background timer | Harness runs no service. A hook that comes late only makes the note late |

### Failure modes

- **The deadline is moved to gain time.** The change is in the task's history, and the mode follows it openly.
- **The session sleeps through the end of a wait.** The first hook afterwards reports it, with the true age.
- **The machine clock jumps.** Times are absolute. A jump can change the mode once; no approval depends on it.
- **A project sets silly numbers.** The least checks and the rule on approvals do not depend on this table.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Modes, guidance, wait, presence | [clock.rs](../../rust/src/clock.rs) | `mode_for`, `guidance`, `wait_budget`, `presence` |
| The wait in a refusal | [hooks.rs](../../rust/src/hooks.rs) | `refuse_until_answered`, `native_prompt_ok` |
| Waiting for an answer | [auth.rs](../../rust/src/auth.rs) | `wait`, `withdraw` |
| Time in every prompt | [brief.rs](../../rust/src/brief.rs) | `prompt_line_for`, `announce_mode` |
| The score's clock rule | [economics.rs](../../rust/src/economics.rs) | `deadline_budget`, `clock_verdict`, `clock_ok` |
| The method | [time-sense.md](../../rust/data/playbooks/time-sense.md) | `harness clock` |

### What is left

1. One table with the project's changes, used by the clock, the hooks and the score. Done when the number in each text comes
   from it. A task that closed on time now scores as on time (#271); the table itself is still to come.
2. The end of a wait, with presence. Done when cases 2 to 4 pass with a fixed clock.
3. The limit on further checks, after the risk class of M2 (#185).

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

On 2026-12-24, at `0491cb0` on Linux: the 27 tests of `clock`, the 25 of `economics` and
`how_long_to_wait_depends_on_the_clock` passed. With the built binary and a pinned clock, a task moved from sprint to blitz,
and the wait from 15 to 0 minutes. The wrong score was seen the same way.

On 2026-12-25, for #271, with a fixed clock: `economics` has 30 tests, including a three-day task
scored in its last half hour as on time, a task past its deadline as failing the clock, a task with
no deadline as uncapped, and a closed task re-scored a week later with the same score. With the
built binary in a throwaway home, a three-day task in its last half hour printed `clock=ok` with
`budget 3d (deadline - created)`, a closed task's score did not move a week later, and
`harness economics diff` refused to compare a `remaining-mode` baseline with a `deadline` score.

### What this cannot show

No session has been measured with and without the numbers, so nothing shows that they help. An experiment on when to put
off work ([RSI-016](../../experiments/rsi-016/README.md)) used synthetic data only and ended by keeping the old policy.

## Open questions

- Are three lanes right for blitz? The playbook says to run everything independent in parallel, but starting a lane takes
  time as well. Proposed: measure the start first.
