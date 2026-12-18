---
name: formal
title: Formal checks (TLA+)
load_when: the task mentions retry, exactly-once, state machines, deadlocks, races, or distributed locks
---
# Formal checks (TLA+)

Use formal methods when interleaving can hide a bug that tests sample too thinly. Default off.

## Method
1. **Trigger, don't habit.** If the goal or DoD talks about retry, at-most-once, locks, or state machines, run `harness formal init <name>`.
2. **Write the real Spec** in `.harness/formal/<name>/spec.tla` — variables, Init, Next, invariants.
3. **Break it once.** Change Next so the invariant fails, run `harness formal check <name>`, confirm TLC refuses, then restore. A check that never failed proves nothing.
4. **Wire the toolchain** in `.harness/tools.toml` (`tlc` / Java) so `harness doctor` names a missing checker.
5. **Attach evidence.** A DoD item runs the check; the evidence id is what "done" cites.

## Checks
- Did TLC fail on a deliberately broken variant before we trusted the green run?
- Is formal scoped to the concurrency seam, not the whole product?
- Is `tlc` declared as a toolchain, not assumed on PATH forever?

## Anti-patterns
- Running TLC on every task.
- Shipping a skeleton Spec that still says `x' = x` with no invariant.
- Claiming "formally verified" without an evidence id.
