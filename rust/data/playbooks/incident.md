---
name: incident
title: Incident Response
load_when: users are being harmed now — errors, wrong data, lost money, a device or site down — or when preparing in quiet times for the day they are
---
# Incident Response

Stop the harm first and find the cause later. Take only steps that can be undone, prepared beforehand where possible. Hurry is when wrong data gets deleted.

## Method
1. **Open it with a fact**: `harness incident "<what is broken, for whom>" --fact "<error rate, report, failing check>" --done "<the number that means restored>"`. The human declares it with one word in the chat. Produces: an incident task and a request id.
2. **One person decides.** Name who leads, who acts and who tells others; alone, do them in that order. Two people changing production at once hide each other's effect. Produces: names in the handoff.
3. **Keep the evidence before you change anything**: the logs, the running version, the configuration, a few affected ids. If the harm cannot wait, note what was lost. Produces: a snapshot.
4. **Ask what changed last**: a deploy, a flag, a configuration, data, a provider. Produces: the first candidate for undoing.
5. **Stop the harm with the smallest step that can be undone**, in this order: switch the feature off, take the release back, move traffic away, add capacity, restart. Steps approved for incidents run at once; for any other, ask and keep working on what does not need it. Check first that the old version can read what the new one wrote. Produces: a mitigation and its time.
6. **Never repair production data by hand in a hurry.** Stop the writing first. The repair is a reviewed script, tried on a copy, later. Produces: a list of affected rows, untouched.
7. **What cannot be taken back needs another lever.** Firmware on devices, an app in a store, a message sent: stop the rollout, switch the server side off, hold the next batch. Produces: the spread, stopped.
8. **Tell people on a rhythm**: who is affected, what is being done, when the next word comes; also when nothing changed. A message to a real person asks first. Produces: `harness report --for business`.
9. **Restored is a number**, read from the users' side and steady for a while, not a deploy that went through. Record it with `harness prove`, then leave a look for tomorrow: `harness task watch "<the number>" --in 1d`. Produces: an evidence id and a follow-up.
10. **Afterwards**: put back every step taken by hand, write the timeline, find the cause (`harness playbook timeline-rca`), and leave what will be different with a date: `harness task improve "<what>" --in 14d`. `harness retro -t <task>` shows what the records say. Produces: `## Timeline` and `## Temporary changes` in the handoff, and a related task.

## In quiet times
- For each service: how it is taken back, tried once on something that is not production.
- The human approves that exact step for incidents: `harness auth grant --like <R-id> --incident`.
- A notification channel, so a question reaches somebody who can answer it.

## Checks
- Is the harm stopped, by a number from the users' side?
- Can every step I took be undone, and is it written down?
- Did I save the evidence before changing the state?
- Does the cause have an owner and a task, apart from this one?

## Anti-patterns
- Looking for the cause while users are still failing → stop the harm first.
- Fixing forward because the bug looks small → take the release back, then fix without the clock.
- Changing three things at once → one step, look at the number, then the next.
- Calling it an incident to get past a question → only the human declares one, and red lines still ask.
- "It recovered by itself" → it will be back; the cause still needs an owner.
