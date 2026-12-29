---
name: long-term
title: Long-Term Engineering
load_when: tempted by a shortcut or a temporary workaround, receiving the same correction a second time, saving facts for future sessions, or running work that spans sessions or models
---
# Long-Term Engineering

Build for the long run: a shortcut is a loan with a recorded principal, interest and repayment trigger, and a temporary arrangement has an end date and an exit. When a correction repeats, put the rule in front of whoever does the work; if it was there already, turn it into a mechanical check and delete the prose.

## Method
1. **Write the loan before taking a shortcut.** Take it only when `harness clock` says blitz or sprint or the human chose it, and say so in the report. Produces: a repayment task, `harness task debt "<principal>" --cost "<interest>" --in 30d` (`--when "<command>"` for an event, `--owner` for somebody else), and its id in the code: `TODO(T-…)`. `harness task debt` lists what is owed.
   - Principal: the proper work you are skipping.
   - Interest: what it costs per week or release (manual steps, risk, confusion).
   - Repayment trigger: a date, event or metric that forces the fix.
   - Owner: who repays it.
2. **Maintain by default.** The default is the proper fix in the owner's code, with tests. "Support for now" is a special arrangement: time-box it, label it in code (`TEMPORARY(<task>, until <YYYY-MM-DD>): <reason>`), and name its exit (what replaces it, who removes it). Produces: code label plus exit task. The same holds for a requirement set aside rather than code: `harness dod waive <id> --why … --until …`, and a waiver renewed again and again is the requirement deleted with nobody saying so — decide it with `harness dod rm`.
3. **Take quick wins only on the path.** A quick win that steps toward the long-term design is fine; one that steps away from it is debt: go back to step 1. Produces: one line in the plan saying which it is.
4. **Read applicable repository guidance and checks first**, then `harness memory search <topic>` and `harness lesson list`; apply what fits. Produces: relevant facts and rules in the plan.
5. **Turn corrections into checks.** When a human, a reviewer or a failed check corrects you, run `harness lesson add "<what happened; the rule that prevents it>"`. When the same lesson appears a second time, mark it (`harness lesson add --same <L-id>`) and ask whether whoever made the mistake had the rule in front of them. No: write it where the next one reads it before the work. Yes: `harness lesson promote <L-id> --check "<command that fails when it happens>"` makes it a mechanical DoD check; then delete the prose rule it replaces from instructions and docs. Produces: lesson id, a rule in its place, or a promoted check.
6. **Choose the scope on first correction.** Put shared requirements in the nearest tracked guidance or test and cite it via `harness inbox triage M-4 --kind feedback --scope project --rule 'AGENTS.md#literal text'`. Use `harness memory add` for permitted preferences or pointers and `harness checkpoint -m` for task state. Keep private messages out of Git.
7. **Make long tasks resumable.** Checkpoint after every decision, finding or commit, and at least every 30–60 minutes: `harness checkpoint -m "changed: <x>; decided: <y>; next: <z>"`. Keep `harness handoff --check` passing, and push work in progress so it survives the machine. Produces: a handoff another session or model can resume from.
8. **Resume by verifying.** Start with `harness brief` and `harness handoff`, then re-run the key check before trusting any "passes" in the log. Produces: a confirmed starting state.
9. **Delete the obsolete and prune bureaucracy (Always Day 1).** When a premise is disproven or a temporary arrangement expires, remove the code, flags, docs and memories built on it. Run `harness retro --hygiene` periodically to catch rubber-stamp gates, oversized `AGENTS.md` prose, and recurring lessons that never became checks; delete any gate whose friction exceeds the real mistakes it prevents. Produces: deletion commit or leaner `.harness/project.toml`.

## Checks
- Does every shortcut I took have a principal, interest, repayment trigger and repayment task?
- Does every temporary arrangement have an end date, a code label and an exit task?
- Did I search memory and recurring lessons before starting?
- Is every correction I received twice now in front of whoever does the work, or a mechanical check with its prose removed?
- Could another model resume this task from `harness handoff` alone?
- Did I delete the code, docs and memories whose premise is gone?

## Anti-patterns
- A "temporary" hack with no end date → time-box it, label it, and file the exit task.
- Debt taken silently → name it in the report with its repayment trigger.
- The same review comment a third time → it should have become a check at the second; promote it now.
- Instruction files growing prose rules → mechanical checks, and delete the prose.
- Re-deriving a fact an earlier session already found → `harness memory search` first.
- Task state stored as memory, or durable facts buried in a handoff → each in its own place.
- A long session with no checkpoints → a crash should never cost more than one step.
- Trusting yesterday's "tests pass" in the handoff → re-run on the current SHA.
