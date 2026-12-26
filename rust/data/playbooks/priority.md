---
name: priority
title: Priority and Focus
load_when: choosing what to work on next, a new human message or deadline-mode change arrives, a task gets blocked, or you are about to sink more time into one sub-problem
---
# Priority and Focus

Work the most important open item first. Rank harm that is already happening above harm that is only possible. Verify only as deeply as risk and remaining time justify, and stop once the work is grounded.

## Method
1. **Survey.** Run `harness brief`, `harness board` and `harness inbox list`; cap this at two minutes. Note what is waiting, what the human asked for last, and which deadline is nearest.

2. **Rank by harm, then by quadrant.** Compare open items in this order; the first match wins:
   1. Harm already happening and still continuing: a production fault, money or data being lost, a user blocked now.
   2. The smallest step that unblocks that harm.
   3. A risk with evidence that it is being exploited now.
   4. A risk that is still only exposure.
   5. Gates, close receipts and paperwork. When the human says to set these aside, they yield.
   6. Everything else.
   A label is not this ranking. The smallest step that ships a fix for happening harm belongs to that harm.
   Then set P0–P3. Urgent: a deadline inside the working window, or someone blocked or losing money now. Important: it advances the human's goal or protects production, money, data or trust. Set flags on `harness task new` (`--urgent` or `--not-urgent`, `--important` or `--not-important`). Also set `--severity incident|exposure|gate|hygiene` (`--severity-evidence "<fact>"` above `hygiene`): the ladder (default `incident > exposure > gate > hygiene`) outranks the quadrant; a gate blocking a higher class is met by a path satisfying both. Give the reason with `--why-urgent` and `--why-important`, and `--harm now` when damage is under way. If a quadrant changes, use `harness task edit`.
   Write four sentences: what is happening now; what is only possible; how the human last ranked it; what you do next. Record them with `harness checkpoint -m`.

3. **Act.** P0: do it now. If the human asked, switch with `harness task focus <task> --from <M-id>`. If you found it yourself, leave focus and use `--task <id>`. Two P0s: take the harm that grows faster and say the order. P1: give it a `--due` and protect the next focus block. P2: `harness delegate --task <id> --role coder "<one bounded instruction>"` and review. P3: leave unscheduled and say so. Cancel with `harness task cancel <id> --why "<reason>"` only if it was your idea and never started, or on their word (`--from <M-id>`).

4. **Human re-rank.** When the human states an order, that order is the work. Record it with `harness task order <id> <id> --from <M-id>`, do it, say the order in one line, and name any remaining exposure in one sentence. Authorization stays separate: an irreversible act still waits on `harness auth request`; while you wait, do the part that is not blocked. A gate or a missing credential is a step to clear or to ask about, and the happening harm stays in hand.

5. **Verification depth = risk × remaining time** (`harness clock`). Register 1–3 checks with `harness dod add "<item>" --check "<command>"`.
   - High (money, auth, schema, data, shared code): with 4h or less left, acceptance plus the main failure path; with more time, add the other failure paths and one real end-to-end path.
   - Medium (user-facing, reversible): acceptance on the real path; add the main failure path when time allows.
   - Low (tooling, docs, copy): the one check that can fail.

6. **Stop when grounded**: acceptance and the main failure path proven on the final tree. Run another check only if failure would change what you ship or tell the human; otherwise `harness done`.

7. **Widen before you dig.** Before more than 30 minutes, or a quarter of time left, on one branch: still the top item on `harness board`? Does it serve the human's request? Does acceptance depend on it? Any no: park it. `harness checkpoint -m "continue|park <branch>: <reason>"`.

8. **Re-rank on triggers**: a new human message (triage first), a `harness clock` mode change, an incident, a finding that shrinks or grows a sub-problem, a task closed, unblocked, or blocked (`harness task block --reason "<fact>" --need "<what only the human can give>" --ask <id>` (send the ask first), then take the next). Update focus and checkpoint. When the order changes, say it in one line and keep working.

## Checks
- Did I read `harness board` and `harness inbox list` before choosing?
- Did I rank happening harm above a label, a gate, or exposure that is only possible?
- Can I say the four sentences: happening, possible, the human's last order, next step?
- If the human re-ranked, did I execute that order and reply?
- Does verification depth fit risk and time left?
- Does every dropped, deferred or delegated item have a reason the human can see?
- Does every task above `hygiene` carry its fact, and did I try the path satisfying both?

## Anti-patterns
- Ranking a potential exposure or a label above a production fault that is already happening.
- Treating a gate or a missing credential as a full stop while the human's goal is still undone.
- Re-arguing an order the human already set, or going silent after they re-rank.
- Working the newest message → re-run `harness board` and justify the pick in one line.
- Marking everything P0 → urgent needs a real deadline or someone blocked now.
- Doing P2 chores on the flagship model → delegate and review.
- A P1 starved by interruptions → give it a `--due` and protect its block.
- Full test ladder for a copy change with 30 minutes left → depth by risk × time.
- Money or auth shipped with only a unit test because time ran short → cut scope, never the risky-path check.
- A third hour on a flake while acceptance has never run → park it and return to acceptance.
- Silently dropping a request → cancel or defer it in the open, with a reason.
