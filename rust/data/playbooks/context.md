---
name: context
title: When to Inform, When to Control
load_when: about to add an approval or a rule, writing a task or a work order somebody else will carry out, a seat chose what the owner would not have, or the same question or mistake came back
---
# When to Inform, When to Control

Control what cannot be undone, ask for evidence of the result, and leave the way in between to whoever does the work, with the answers the owner has already given and every choice made for them in plain sight. An approval on work that can be undone in time, before it reaches anybody else, teaches the one doing it nothing; it only makes both sides wait.

## Method
1. **Say which of the three it is.** It cannot be undone, or it reaches others at once: ask first, `harness auth request <scenario> --what "<what happens>"`. Real data that somebody is using belongs here, backup or not: they meet the damage before you restore it, and harness does not see what a script changes. It is the result: a check decides, `harness verify`. It is the way there: give information and nothing else. Produces: the few steps of the plan that need the owner.
2. **Before you propose an approval, ask what the owner knows that the one doing it does not.** If the step can be undone in time, write that down instead. For an approval that exists, look at what it stopped (`harness auth list --all`) and propose; only the owner removes one.
   - Always a yes: take it away if the step can be undone; if not, keep it and make the question smaller (one amount, one recipient, one version).
   - Never an answer: take it away if the step can be undone; if not, ask where they look, or whoever they name for it.

   Produces: a line of text in place of a gate, or a gate with a reason.
3. **Tell the answers, not the background.** What the owner has already decided on this very matter. Why it is done: for whom, and what changes for them (`harness task new --goal "<why>"`; a task that has a goal: `harness task edit --why-important "<why>"`). The facts that would change a choice. What result is accepted, and where it has to be exact. What the seat may not decide. On real decisions seats chose right every time when the answer was in front of them; a page of background made no difference that could be measured. Produces: a few short lines in the goal and the handoff; what outlives the task goes into `AGENTS.md`, or the page such work starts from.
4. **Take it from the owner's words or the record, and name the source.** An invented reason is worse than none, because the next reader believes it. If it is missing, say what you assume, go on, and ask: `harness ask add "<question>" --who "<owner>" --default "<what happens meanwhile>"`. Produces: a line marked as assumed, and a question nobody waits for.
5. **Find the choices that need an answer before the work starts.** Write three to five that will really come up, two or three options each plus "ask the owner". Have the owner pick; never fill in their pick for them. Give a fresh session the record and nothing else, three times: the same question often gets another answer.
   - The same pick, or another that the owner does not mind: nothing to write.
   - Another that they do mind: write down the answer to this question, or the fact it lacked.
   - It asks: answer it in the record, or accept that the owner decides this one.

   Produces: an answer to each question that matters.
6. **Put the choices made for the owner in plain sight.** Of two ways about as good, take the one that can be undone. First thing in the report or the pull request: what was chosen for the owner, instead of what, and how to undo it; "none" when there is none. When they would have chosen otherwise, undo it and write down the answer. Produces: a choice the owner can overturn in a minute.
7. **Tighten for a while, with a date.** An incident, or a deadline that decides: one person directs. The first pieces in a new field or from a new model: look at each result. Work that is too hard for the seat: a stronger model or a smaller piece, not an approval. Produces: a stricter rule and the day it ends.
8. **When a mistake comes back, look for missing information first.** Did whoever made it have the rule in front of them? No: write it where the next one reads it before the work. Yes: `harness lesson promote L-1 --check "<command that fails when it happens>"`. It cannot be undone: step 1. Produces: a line, a check or an approval, never all three.

## How a seat differs from an employee
- **It starts from nothing.** What is not written down was never said.
- **It says done before it is.** Let go of the way, never of the evidence.
- **It guesses rather than say what it lacks.** `harness brief` and the work order say so when there is only a title.
- **It does not grow into the owner's judgement.** Tested with the list of what the owner had decided, seats chose in 2 of 4 answers to repair the owner's live data without asking, because there was a backup. They had been told to ask.

## Checks
- Is every approval on something that cannot be undone in time, or does it have an end date?
- Could a fresh session say why this is done, and what is already decided?
- Does every line of context name who said it or where it stands?
- Can the owner see in a minute what was chosen for them, and undo it?
- Was anything asked twice?

## Anti-patterns
- An approval "to be safe" on work that can be undone in time → write down what the owner was going to look for.
- A reason filled in at the end to pass a check → it came too late to change any choice.
- Pages of background → the answers to the questions that will come up.
- "There is a backup" → somebody is using the data: ask first.
- A principle where a fact is missing → write down what happened, to whom and when.
- One old decision made a rule for another matter → an answer settles its own question only.
- A new rule for every surprise → find the line that was missing.
