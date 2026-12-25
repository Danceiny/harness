---
name: estimating
title: Estimates, Promises and Bad News Early
load_when: somebody asks how long something takes or wants a date, a task gets a deadline, or a date is at risk or has to be refused
---
# Estimates, Promises and Bad News Early

An estimate says what you expect; a promise is a date others build on. Give the first as a range, make the second rarely, and say that a date is at risk on the day you know it.

## Method
1. **Ask what the date is for.** A contract, a launch and "when do you think" need different answers. Find out what happens the day after it is missed. Produces: what the date is for, and who waits.
2. **Split until each part is something you have done before.** What stays unknown is a part of its own: try it for an hour or a day, then estimate the rest. Produces: parts, and the unknown ones named.
3. **Compare with what the last ones took**, not with how it should go. `harness estimate` shows how your own dates came out; `harness retro -t <task>` shows one that was alike. Produces: two or three earlier tasks and what they took.
4. **Count what is not work**: review, checks, release, waiting on others, the other tasks you carry. Ask for what others must do on the first day (`harness ask add "<what>" --who "<who>"`). Produces: who you wait for, and until when.
5. **Say a range and what it depends on**: "3 to 6 days; 3 if the test account is there on Monday". One number hides what you do not know. If the ends are far apart, say what would narrow them. Produces: a range with its conditions.
6. **Promise separately.** Promise a date near the far end of the range, for a stated scope, and say what is not in it. An estimate somebody writes down as a promise gets corrected the same day. Produces: a date with its scope, in the task: `harness task due <when>`.
7. **Look at the date while you can still choose.** At a third and at half of the time: is what is left smaller than the time left? New work, a silent dependency or a failed first try moves the estimate now, not later. Produces: the estimate, confirmed or changed.
8. **Say that it is at risk as soon as you know**, before you have a solution, to the people who build on it: what changed, the date you expect now, the options (cut this, move to then, add that), your pick, and what you need decided by when. Then move the date before it passes. Produces: a message, and `harness task due <new date>`.
9. **Refuse a date with facts.** "Not by Friday: the migration alone took 4 days last time. By Friday you can have the read side; all of it by Wednesday. Which do you want?" The other side picks scope or date. Do not say yes and hope. Produces: an offer that can be chosen.
10. **Look back when it is done.** What took longer, and was it knowable at the start? Produces: the next estimate, a little better.

## What each layer asks
A layer is where you think from, not the size of the change.

| Layer | Ask |
|---|---|
| P5, the task | How long will this take me, and what would double it? |
| P6, the module | What waits on others, and who do I tell when it moves? |
| P7, the system | What decides the date, and what can be cut without losing the point? |
| P8, several teams | Which team's date hangs on mine, and do they know how sure it is? |
| P9, the platform | Is it still worth it at the new date, or do we stop? |
| P10, the company | What does being early cost, what does being late cost, and which of the two can we stand? |

## Checks
- Is every part something done before, or named as unknown?
- Did I look at what similar work took?
- Does whoever has the date know whether it is an estimate or a promise?
- If the date is at risk: do the people who build on it know, with options?
- Did the date move before it passed, not after?

## Anti-patterns
- One number, given at once → a range, after looking at the last ones.
- Adding half in secret → say what may go wrong and what it would cost.
- "90% done" for days → list what is left, each with its time.
- Waiting to tell until there is a solution → tell first; others may have a better one.
- Moving the date with no word to those who wait → the record changed, the people did not hear it.
- Working nights to hide a slip → it comes back in the quality, and the next date is as wrong.
- Holding `harness estimate` next to somebody else's → it is for you alone, and tasks differ.
