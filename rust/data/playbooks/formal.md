---
name: formal
title: Formal checks (TLA+)
load_when: the task mentions retry, exactly-once, state machines, deadlocks, races, or distributed locks
---
# Formal checks (TLA+)

Use formal methods when interleaving can hide a bug that tests sample too thinly. Default off.

## Method
1. **Trigger, don't habit.** If the goal or DoD talks about retry, at-most-once, locks, or state machines, run `harness formal init <name>`. The suggestion from `harness intake` matches whole words.
2. **Write the real Spec** in `.harness/formal/<name>/<module>.tla` — variables, Init, Next, invariants — and name them in `<module>.cfg` (`INVARIANT` or `PROPERTY`). The module name matches the file name; `harness formal init` already got that right.
3. **Keep the broken variant.** `<module>_broken.tla` is the same model with one deliberately wrong transition; `harness formal check <name>` runs both and passes only when the model holds and the broken variant violates a property. A parse error in either file is a failure, not a violation.
4. **Wire the toolchain** in `.harness/tools.toml` (`tlc` / Java) so `harness doctor` names a missing checker.
5. **Attach evidence.** A DoD item runs the check; the evidence id is what "done" cites.

## Checks
- Did the broken variant violate a property, not just fail to parse, on the same run?
- Does the config name at least one invariant or property?
- Is formal scoped to the concurrency seam, not the whole product?
- Is `tlc` declared as a toolchain, not assumed on PATH forever?

## Anti-patterns
- Running TLC on every task.
- Shipping a skeleton Spec that still says `x' = x` with no invariant.
- Deleting or weakening the broken variant to make the check pass.
- Claiming "formally verified" without an evidence id.
