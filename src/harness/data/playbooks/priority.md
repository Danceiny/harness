---
name: priority
title: Priority and Focus
load_when: choosing what to work on next, a new human message or deadline-mode change arrives, a task gets blocked, or you are about to sink more time into one sub-problem
---
# Priority and Focus

Work the most important open task first, verify it only as deeply as its risk and the remaining time justify, and stop once it is grounded. Before going deep on any one branch, spend two minutes on the whole picture.

## Method
1. **Survey.** Run `harness brief`, `harness board` and `harness inbox list`; cap this at two minutes. Produces: three lines of notes: what is waiting, what the human asked for last, which deadline is nearest.
2. **Classify.** Urgent: a deadline inside the current working window, or a user, the human or production is blocked or losing money now. Important: it advances the human's stated goal or protects production, money, data or trust. Set both flags on `harness task new` (`--urgent` or `--not-urgent`, `--important` or `--not-important`); when an existing task changes quadrant, change it with `harness task edit`, record why with `harness checkpoint -m`, and treat it by its new quadrant. Produces: P0–P3 for every open task.
3. **Act by quadrant.** Produces: an owner (you, a flash worker, nobody) and a slot for every task.
   - P0, urgent and important: do it now, yourself. If the human asked for it, switch on their word: `harness task focus <task> --from <M-id>` sets the task in hand aside. If you found it yourself, leave the focus where it is and work it with `--task <id>`: putting the task in hand down is the human's call. With two P0s, take first the one whose harm grows faster and tell the human the order.
   - P1, important only: schedule and protect it: give it a `--due`, reserve the next focus block, and let no P2 take that block.
   - P2, urgent only: delegate it to the flash tier with a tight DoD (`harness delegate --task <id> --role coder "<one bounded instruction>"`) and spend your time reviewing the result, not producing it.
   - P3, neither: leave it unscheduled and tell the human. Cancel it (`harness task cancel <id> --why "<reason>"`) only when it was your own idea and never started, or on their word (`--from <M-id>`).
4. **Set verification depth = risk × remaining time** (from `harness clock`) and register the 1–3 checks with `harness dod add "<item>" --check "<command>"`. Produces: the verification plan as DoD items.
   - High risk (money, auth, schema or data, shared code): with ≤ 4h left, acceptance plus the main failure path on the real path, cutting scope rather than either; with more time, add the other failure paths and one real end-to-end path.
   - Medium (user-facing, reversible): acceptance on the real path; add the main failure path when time allows.
   - Low (internal tooling, docs, copy): the one check that can fail, nothing more.
5. **Stop when grounded**: acceptance proven on the final tree and the main failure path proven. Run a further check only if its failure would change what you ship or what you tell the human; otherwise run `harness done`. Produces: a closed task or a named gap.
6. **Widen before you dig.** Before spending more than 30 minutes, or a quarter of the remaining time, on one branch, take two minutes and answer: Is this still the most important item on `harness board`? Does it serve what the human actually needs (re-read their request)? Does acceptance depend on solving it? Any "no": park the branch. Produces: `harness checkpoint -m "continue|park <branch>: <reason>"`.
7. **Re-prioritize on triggers**: a new human message (triage it first), a mode change in `harness clock`, an incident, a finding that makes a sub-problem obsolete or larger, a task closed or unblocked, a task blocked (record it with `harness task block --reason "<fact>" --need "<what only the human can give>"` and take the next one). Produces: an updated focus and one checkpoint line.
8. **Say the order out loud**: when the order changes or two of the human's requests conflict, state the default order and the reason in one line and keep working. Produces: one line in your reply.

## Checks
- Did I read `harness board` and `harness inbox list` this turn before choosing what to do?
- Is the task I am working on the highest-priority one I can advance right now?
- Can I name the change's risk class and say why my verification depth fits it and the time left?
- Are acceptance and the main failure path proven, and would each further check I plan change the outcome if it failed?
- Am I still inside the time share I gave this branch?
- Does every dropped, deferred or delegated item have a reason the human can see?

## Anti-patterns
- Seeing the leopard through a tube (hours deep in one branch, blind to the board and to what the human needs) → the two-minute whole-picture check before every deep dive.
- Working the newest or most interesting message → re-run `harness board` and justify the pick in one line.
- Marking everything P0 → urgent needs a real deadline or someone blocked now; otherwise schedule it.
- Doing P2 chores yourself on the flagship model → delegate them with a DoD and review the result.
- A P1 starved by a stream of interruptions → give it a `--due` and protect its focus block.
- The full test ladder for a copy change with 30 minutes left → depth by risk × time.
- A money or auth change shipped with only a unit test because time ran short → cut scope, never the verification of the risky path.
- A third hour on a curious flake while the acceptance check has never run → park it with a checkpoint and return to acceptance.
- Silently dropping a request → cancel or defer it in the open, with a reason.
