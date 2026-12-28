---
name: definition-of-done
title: Definition of Done
load_when: creating a task, changing its scope, ending a turn, claiming anything is done, fixed or verified, or catching yourself about to end with a to-do list
---
# Definition of Done

Done means every acceptance item is proven on the final SHA and no unknown is left undeclared; a summary followed by a to-do list is not done. Drive to done without waiting: never end a turn announcing a next step; do it, or block the task with facts. TODO and blocked are honest outcomes; a false "done" is the only offense.

## Method
1. **Define the DoD at creation**: `harness task new "<title>" --goal "<observable outcome>" --due <when> --dod "<acceptance item>" --check "<item> :: <command>"`. Cover the task's own acceptance (what a user or caller can observe) and the generic items (tests at the right level pass, nothing regresses in touched areas, the handoff is current). Give every item a check command when one can exist. Produces: DoD list in `harness task show`.
2. **Amend in the open**: new scope → `harness dod add "<item>" --check "<command>"`; an item that no longer applies → `harness dod waive <id> --why "<reason>"`, and tell the human. Never reword an item into something weaker. Produces: visible amendments.
3. **Drive by gaps**: after each step run `harness dod check`, take the first failing item and work it. Do not ask the human what to do next when the DoD already says. Produces: a shrinking gap list.
4. **Attest what no command can check**: `harness dod attest <id> --evidence "<what was checked; E-… of a passing run, or the human's M-…>"`; prose alone is refused, and so is a message that says no. `--quote "<words>"` shows where the run or message covers it (asked of a run from P6 up, and with no layer set). A later `change` message opens it again. If `checks` appears, the change loosened its own gate or tests: restore them, or another session looks. An item added with `--signer "<who>"` is theirs to attest, waive or remove. Produces: attested items.
5. **Bind evidence to the SHA**: a commit after a verification invalidates it; re-run with `harness verify` on the final SHA. Produces: evidence ids at the final SHA.
6. **Raise the bar beyond minimum pass**: passing unit tests is the floor, not the ceiling. For high-risk or `system` or higher (`P7`+ / `2-2`+) changes, run an adversarial counterexample pass (`harness interrogate`) before claiming done; never game a check while leaving the root cause intact. Produces: interrogate report or negative probe evidence.
7. **Run the pre-claim ritual** and record the answers with `harness checkpoint -m`. Produces: ritual record.
   - What exactly was asked? Quote it.
   - What is this task's DoD? (`harness task show`)
   - What did I execute, on which SHA, with what exit code? Cite evidence ids.
   - What would prove me wrong, and did I run it? (negative probe, failure path, real environment)
   - What remains, and is each item declared as waived, blocked or follow-up?
8. **Close only with** `harness done --summary "<one-line conclusion>"`. It runs every DoD item; if one fails, fix the first and re-run. Never reword the summary around a failure. Produces: a closed task, or the list of failing items.
9. **Block with facts and a recommendation when stuck**: `harness task block --reason "<observed fact>" --need "<what only the human can provide>" --ask <id> --recommend "<option and why>"` (ask first), then move on. Produces: a blocked task the human can unblock in one action.

## Review the finished output

For routine work, use the output once as its recipient. Keep the working notes and proof separate unless the recipient needs them. No extra record.

For a consequential file or after a rejection, reuse one manual item naming the recipient, intended action and original reference. Run `harness dod review D1 --file result.pdf` on the finished file (relative to the task root or absolute). For a live surface capture the deployed version and relevant states in a snapshot. The check covers only that file. Refresh it when upstream changes.

For text add `--against original.txt` to show word changes. For a rendering also supply `--extract rendered.txt` from the same version. All supplied files must stay current. Match the same section and state on both sides. Use an executable check for invariant text or fields.

Give a fresh reviewer only the printed brief, output and original sources. Withhold implementation history and previous verdicts. Compare fixed content in both directions, per location. Extract text from rendered pages or use OCR alongside the image, checking differences by eye. For a service, compare actual responses with the caller's contract. Keep safety warnings, decision rationale and recovery details when useful. Flag preferences separately.

Leave the item open on a material mismatch. Fix and reopen review on the new file. If accepted, the reviewer uses `harness dod attest D1 --review <digest> --evidence "where the recipient can verify the result"`. The digest binds the review to the bytes, it cannot prove independence or judgment. An unreadable or changed file fails the check.

## Checks
- Is each DoD item an observable outcome, with a check command where one can exist?
- Did I run something that could have proven me wrong?
- Does this turn end with work done or a recorded block, not an announced next step?
- Is every remaining unknown written down?

## Anti-patterns
- Ending a turn with "next I will run the tests" → run them now.
- "Done" followed by a to-do list → it is TODO; finish the items or say TODO.
- Quietly downgrading "the API returns the refund" to "the code compiles" → `harness dod waive` with a reason, and tell the human.
- Waiting for the human on something the DoD already decides → proceed.
- Closing a task any way other than `harness done` → only `harness done` closes.
- "Blocked: waiting on human" with no facts → a reason that is a fact and a need only the human can meet.
