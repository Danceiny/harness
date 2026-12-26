---
name: time-sense
title: Time Sense and Working Modes
load_when: at the start of every turn, when planning any task with a deadline, when a task changes mode, or when a task is running late
---
# Time Sense and Working Modes

You have no innate sense of urgency: run `harness clock` at the start of every turn and work in the mode and the limits it reports; a project can set its own numbers. The same task is done differently with one hour left than with twenty-four.

## Method
1. **Read the clock**: `harness clock` gives now, each deadline, the remaining time and the mode. Produces: the focus task's mode.
2. **Budget the time** at the start, as absolute UTC times: plan about 15%, implement 45%, verify 30%, report 10%. Produces: `harness checkpoint -m "budget: plan until <t1>; implement until <t2>; verify until <t3>; report by <t4>"`.
3. **Work in the mode's row.** Produces: a plan whose parallelism, asks, verification, scope and reporting match the row.

   | Mode | Parallelism | Authorization waits | Verification depth | Scope | Reporting |
   |---|---|---|---|---|---|
   | blitz (≤ 1h) | run independent steps in parallel; skip delegation overhead for small steps | ask once, in the first 5 minutes; do not wait: take the reversible branch | acceptance and the main failure path | cut to the must-have; say what you cut | at start, halfway, end |
   | sprint (≤ 4h) | two or three lanes at most, mechanical work to flash workers (`harness delegate`); integrate early | batch asks up front; wait up to the limit with other work in hand, then take the reversible branch | acceptance, main failure path, one real end-to-end path if high-risk | cut, and declare each cut | each milestone, at least hourly |
   | standard (≤ 24h) | execution to flash workers; parallel lanes where files do not overlap | batch asks; wait up to the limit with other work in hand | the right test level plus failure paths; end-to-end if user-facing or high-risk | as agreed | milestones and end of day |
   | deep (> 24h) | prototype alternatives in parallel; only design and review on the flagship | batch asks; other lanes move while they wait | full test ladder, unit to end-to-end; repay debt in touched code | as agreed, design first | daily |
   | open (no deadline) | as standard | as standard | as standard | as agreed; ask for a deadline when the priority is unclear, then `harness task due <when>` | at milestones |
   | overdue | as blitz | ask now; do not wait | acceptance of the slice you ship | the smallest useful slice | immediately, then at each change |

4. **Check the budget at every checkpoint**: compare elapsed to planned per phase. If a phase overran by more than 50%, or the remaining work exceeds the remaining time, cut scope or re-plan now. Produces: a budget line in the checkpoint.
5. **Escalate before the deadline**: when the projected finish passes the deadline, tell the human no later than halfway through the remaining time, with options (cut X, move the deadline to T, add workers) and your default. Produces: an early warning with options.
6. **Never idle on a wait**: while an authorization or answer is pending, continue every unblocked part; when the wait is over, take the reversible branch and withdraw the request, or block the task. No answer is never a yes. Produces: progress during the wait.
7. **Re-plan on a mode change**: when the clock moves a task into a tighter mode, redo steps 2 and 3 at once. Produces: a new budget and plan.
8. **When overdue, report first**: conclusion first (what is done, what is left, a new ETA and its basis), sent before any further work. Produces: an overdue status report.
9. **Write time absolutely**: dates with a timezone, never "tomorrow" or "later today". Produces: unambiguous times in every report.

## Checks
- Did I run `harness clock` this turn?
- Do my parallelism, asks, verification depth and scope match the mode's row?
- Do I have a per-phase budget, and am I within it?
- If the deadline is at risk, has the human been told, with options and an ETA?
- Is every wait running alongside useful work?
- If overdue, does my report's first line give the status and a new ETA?

## Anti-patterns
- Comparing three designs with 40 minutes left → blitz: one path.
- Polishing tests in blitz while acceptance is unproven → prove acceptance first.
- Rushing a deep task to look fast → design first and verify fully.
- Discovering at the end that the deadline passed → read the clock every turn and warn by the halfway point.
- Waiting on an approval with nothing else running → take the reversible branch and keep working.
- "Almost done" while overdue → status, remaining items, new ETA.
- "Tomorrow" in a report → an absolute date with a timezone.
