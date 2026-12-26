---
name: takeover
title: Taking On a System
load_when: taking on a system, service or directory that somebody else built or that nobody can explain any more, handing one over before leaving, or bringing a new person or agent into it
---
# Taking On a System

You own a system when you can run it, prove a change to it, and say whom it serves and where it breaks. Reading alone gives none of that. Run it first, follow one real request, change one small thing, and write down whatever you had to find out.

## Method
1. **See what is already known**: `harness takeover <path>` for a directory, `harness takeover` for the whole repository. It ends with what could not be found; that list is your plan. Produces: the open questions, as a task if you want one (it prints the line).
2. **Ask the one who leaves, before they leave.** An hour with them saves a month. Let them show, not tell; you type. Produces: answers with a name and a date.
   - What do you do by hand, how often, and what happens when nobody does it?
   - What wakes you up, and what do you do first?
   - What are you afraid to touch, and why?
   - What looks wrong and is on purpose? What looks right and is not?
   - Who calls you when it breaks? Who uses it without having told anybody?
   - Which accounts, certificates, domains, contracts and scheduled jobs are in your name, and when do they expire?
   - What did you try that did not work? What would you do next?
3. **Make it run, then verify it.** On your own machine, from what is written down only. Every step that was missing is a finding: write it where the next one looks. Then the gate: `harness verify`. If it fails before you changed anything, that is where you start. Produces: a passing run, or the reason there is none.
4. **Follow one real request end to end.** Pick one that matters to a user, take a real id, and follow it from the entry to the storage and back, in the code and in the logs (`harness playbook call-chain`). Do not read the rest yet. Produces: a hop table, and the first list of who depends on whom.
5. **Read where it moves and breaks.** Take the files changed and repaired most, then the incidents and root causes. A file that is repaired again and again is where the design no longer fits. Produces: three places that worry you, each with a reason.
6. **Change something small and safe, all the way out.** A real change that a user or a colleague notices, easy to take back. It shows how review, release, watching and rollback work here. Produces: a released change and what the way out was like.
7. **Write down what you had to find out**, each in its place: a fact with `harness memory add`, a decision you reconstructed with `harness template adr`, a way of working with `harness playbook add`, setup steps in the README. Mark a guess as a guess. Produces: a shorter list the next time `harness takeover` runs.
8. **Say when you own it.** Name the date, tell those who depend on it, and move the alerts, the accounts and the ownership file. Until then the old owner is still asked. Produces: an owner on record.

## When not to rewrite
- You cannot yet say what it does for whom. A rewrite then loses what nobody told you.
- The reason is that the code is ugly, old or in another language. None of these harms a user.
- Nobody can prove that the new one behaves like the old one. Write tests around the old one first; often that is enough.
- It would replace everything at once. Take over one path, run both, compare, and only then switch.

Rewrite a part when what it was designed for is no longer true, you can name the difference, and keeping it costs more each month than replacing it. Write the decision and what would stop it (`harness template adr`).

## Bringing somebody in
- Before the first day: access works, and somebody else has followed the setup steps on a clean machine.
- The first task is real, small and reviewed: a user or colleague is waiting for it, it fits in a day or two, it can be taken back, and it goes all the way out. No made-up exercise.
- One named person answers questions. Everything asked twice is written down by the newcomer, who still sees what the others no longer do.
- Give the goal, the boundary and whom to ask, not the steps. Raise the size of the work, not the number of tasks.
- An agent gets the same: the takeover page, the goal, what it may decide alone, and a check that shows the result.

## What each layer asks
A layer is the height you think from, not the size of the system.
- **P5, the task**: Can I run it? Can I prove that my change works and broke nothing?
- **P6, the module**: What does this module promise, and to whom? Which of its promises does no test hold?
- **P7, the system**: Where does it break? What was it designed for that is no longer true: load, data, users, team?
- **P8, across teams**: Who relies on it without telling anybody? Who has to agree before it changes, and who pays when it stops?
- **P9, the platform**: Keep, replace or retire it? What does keeping it cost, and what cannot be done because of it?
- **P10**: Should we own this at all?

## Checks
- Did I run it and see its verification pass before I judged it?
- Did I follow a real request, not only the code?
- Has one change of mine gone all the way out?
- Is every answer I got written where the next one looks, with who said it?
- Is each question still open named, with whom to ask?

## Anti-patterns
- Reading everything before running anything → one request, end to end.
- Proposing a rewrite in the first month → write down what it does for whom, then decide.
- Deleting what looks unused → ask, watch its calls for as long as its longest cycle (a month, a quarter, a year), then switch it off before you delete it.
- A handover that is a document nobody tried → the new owner does it, the old one watches.
- Taking the newest name in the history for the owner → a name is somebody to ask, no more.
- A first task that nobody needs → the newcomer learns that work here does not matter.
