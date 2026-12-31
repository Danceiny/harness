---
name: priority
title: Priority and Focus
load_when: choosing what to work on next, a new human message or deadline-mode change arrives, a task gets blocked, or you are about to sink more time into one sub-problem
---
# Priority and Focus

Work the most important open item first. Rank harm that is already happening above harm that is only possible. Verify only as deeply as risk and remaining time justify, and stop once the work is grounded.

## Method
1. **Survey.** Run `harness brief`, `harness board` and `harness inbox list`; cap this at two minutes. Note what is waiting, what the human asked for last, and which deadline is nearest.

2. **Record what delay costs.** In `harness task new` or `harness task edit`, separate importance (who depends on this?) from urgency (what is lost by waiting?). Use `--goal` for the purpose. Record facts once.
   - **P0** needs immediate intervention. For ongoing harm use `--harm now --why-urgent "orders are failing"`. For an irreversible loss give the latest safe start in `--critical-at` (absolute ISO timestamp), the closing time in `--due` and the loss in `--why-urgent`. That window ends at the deadline. A board can have no P0.
   - **P1** protects a commitment or critical dependency. Use `--why-important` to name the commitment or business impact. A prerequisite can inherit priority while it blocks delivery.
   - **P2** is ordinary work. `--due`, time spent waiting, overdue status and `--urgent` alone cannot raise its level.
   - **P3** is work explicitly deferred with `--not-important`.
   Use `--severity` for the project's class and `--severity-evidence` for its fact above the lowest class. A label alone cannot establish ongoing harm. Record what is happening now, what is only possible, the human's last order and the next step with `harness checkpoint -m`.

3. **Act.** Take the smallest permitted step that relieves the most immediate harm. Keep focus unless the human asks to switch (`harness task focus <task> --from <M-id>`). Use `--task <id>` for side work. Protect P1 delivery, queue P2 normally and leave P3 unscheduled. When harm ends, update the facts with `harness task edit --harm none` and reassess the remaining work.

4. **Human re-rank.** Record the order with `harness task order <id> <id> --from <M-id>`. Honor it among the named tasks and explain any P0 that must go first. Priority never grants permission. If an irreversible action needs `harness auth request`, work on the allowed part while waiting.

5. **Verification depth = risk × remaining time** (`harness clock`). Register 1–3 checks with `harness dod add "<item>" --check "<command>"`.
   - High (money, auth, schema, data, shared code): with 4h or less left, acceptance plus the main failure path; with more time, add the other failure paths and one real end-to-end path.
   - Medium (user-facing, reversible): acceptance on the real path; add the main failure path when time allows.
   - Low (tooling, docs, copy): the one check that can fail.

6. **Stop when grounded**: acceptance and the main failure path proven on the final tree. Run another check only if failure would change what you ship or tell the human; otherwise `harness done`.

7. **Widen before you dig.** Before more than 30 minutes, or a quarter of time left, on one branch: still the top item on `harness board`? Does it serve the human's request? Does acceptance depend on it? Any no: park it. `harness checkpoint -m "continue|park <branch>: <reason>"`.

8. **Re-rank on triggers**: a new human message (triage first), a `harness clock` mode change, an incident, a finding that shrinks or grows a sub-problem, a task closed, unblocked, or blocked (`harness task block --reason "<fact>" --need "<what only the human can give>" --ask <id>` (send the ask first), then take the next). Update facts and checkpoint. When the order changes, say it in one line and keep working.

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
- Marking overdue work P0 → check whether delay still causes real harm.
- Giving every task a commitment → use `--goal` for routine context.
- A P1 starved by interruptions → protect its next focus block.
- Full test ladder for a copy change with 30 minutes left → depth by risk × time.
- Money or auth shipped with only a unit test because time ran short → cut scope, never the risky-path check.
- A third hour on a flake while acceptance has never run → park it and return to acceptance.
- Silently dropping a request → cancel or defer it in the open, with a reason.
