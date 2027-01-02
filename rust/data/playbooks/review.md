---
name: review
title: Reading Somebody Else's Change or Design
load_when: reviewing somebody else's change, branch, pull request or design, writing a finding, disagreeing about one, or answering a review of your own work
---
# Reading Somebody Else's Change or Design

Ask first whether it is the right thing, then whether it holds, then whether it can be read. Say what has to change in a form its author can act on, and say what you did not look at.

## Method
1. **Get the facts.** `harness review <branch>` (a colleague's branch, after `git fetch`), `harness review <base>..<tip>`, or `harness review -t <task>`. It shows what the change touches, its tests, what its author says and what is not known, and runs nothing. Produces: the page.
2. **Is it the right thing?** Say in one sentence what the change is for, from the issue or the scope, before you read the code. Then: does the change do that, only that, and does something here do it already? A wrong direction is said at once and alone; findings about lines wait. Produces: the sentence, or the one finding that stops the review.
3. **Does it hold?** Begin where a mistake costs most: data, contracts, money, access. Take one real input through the changed path to the end. Then what is not in the diff: the other callers, the empty and the double case, the failing dependency, the old version still running beside the new one. Produces: findings.
4. **Would a test notice?** Name one way to break the changed line and find the test that fails then. Where you can run it safely, do: a finding with a failing run needs no argument. Produces: a run, or a finding.
5. **Check the claims.** Commit messages, comments and the description say what was meant. For each that matters, find the line or the run that shows it. Produces: claims without support, as questions.
6. **Can it be read?** Only now names, structure, comments. Where you had to read twice, the next one will too. Produces: a few remarks, marked as such.
7. **Write each finding** with three parts: where (`src/refund.py:42`), what happens (which input leads to which wrong result), and how bad. Produces: the list, the worst first.
   - **Must change**: wrong result, loss, exposure, or a promise broken. The change does not go in with it.
   - **Should**: works, and will cost somebody later. The author decides and says why.
   - **Question**: you do not know. Ask it as one; do not dress a guess as a fault.
8. **Close it.** Say what you read, what you did not, and whether anything must change. For a task here each finding becomes an item, `harness dod add "<finding>" -t <task>`; when none is open, sign as the page shows. The session that did the work cannot sign. Produces: the signature, or open items.

## Handoff after a retry
For a local task, `harness delivery review -t TASK` lists revision drift and failed attempts alongside the evidence for each item. Inspect the failure even after a passing retry. Check whether the change addresses the same cause. A passing run, CI signal or merge cannot establish recipient acceptance. For a tracked request, record the actual receipt and use `harness delivery report` to find follow-ups.

## A design
Read it before the code exists: a changed sentence is cheaper than a changed system. Look for the problem with its number, the options that lost and why, what happens when each dependency fails, how it goes out and comes back, what it costs to run, and what would show that it was wrong. A design with one option has not been compared with anything. The commonest gap is what is not written: ask what was left out on purpose.

## What each layer looks for
The layer is the angle, not the size of the change. Each asks its own question and those above it in this list.
- **P5, a task**: does it do what it says, and would a test notice if it did not?
- **P6, a module**: does it keep the module's contract, and who depends on what changes?
- **P7, a system**: what happens when a part fails or load is ten times as high, how is it taken back, and what was not chosen?
- **P8, several teams**: which team's assumptions change, and did that team agree, not just hear of it?
- **P9, a platform**: should this exist at all, and what does it commit us to for years?
- **P10, the company**: what does this make us depend on that we cannot leave again?

## What not to comment on
- What a formatter or linter decides. If it matters, make it a check.
- Another way that is only yours. If both work, the author's stands.
- What was there before and is not touched: file it (`harness task new "<title>" --no-focus`).
- The person. Write "this reads the balance twice", not "you forgot".

## Disagreeing
Say what would change your mind, and ask the same of the other. Settle it with a run, a number or a written rule before an opinion. After two rounds without a new fact, talk; then whoever answers for the module decides and the decision is written down with its reason (`harness ask add`). Must-change findings are not traded for peace, and preferences are not raised to must-change.

## Receiving a review
Answer every finding: changed (where), not changed (why), or filed (which task). A question means the code did not say it: put the answer in the code, not only in the reply. Try to reproduce a finding before you argue with it. A change made after the review is read again. Do not take a finding as an order either: a wrong one is answered with the run that shows it.

## Checks
- Can I say in one sentence what the change is for?
- Did I look at what is missing from the diff, not just at what is in it?
- Does each finding say where, what happens and how bad?
- Are guesses written as questions?
- Did I say what I did not read or run?

## Anti-patterns
- Twenty remarks on names and none on the lock → worst first; drop what nobody would act on.
- "Looks good" after a minute on a migration → say what you read and what you looked for.
- Trusting the description → the diff is what goes in.
- Asking for a rewrite in the last round → direction is the first question.
- Signing because tests pass → they pass on what somebody thought of.
- For a finished file such as a report or a page → `harness dod review D1 --file <file>` has its own brief.
