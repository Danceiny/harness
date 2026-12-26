---
name: upkeep
title: Upkeep
load_when: something nobody asked about is due (old dependencies, a check that passes and fails by turns, a certificate, a restore nobody rehearsed), an alert keeps coming back, or deciding what to stop looking after
---
# Upkeep

A system that nobody touches still ages. Look at what is due, find out whether it is real, and either do it, give it an owner and a date, or decide on record to leave it.

## Method
1. **Look.** `harness upkeep` lists what is due with the fact behind each line. It looks nothing up online and runs nothing. Produces: the list.
2. **Ask whether it is real, before anything else.** An old lockfile is not a vulnerability: run the ecosystem's own audit tool (`cargo audit`, `npm audit`, `pip-audit`) through `harness prove -- <command>`. A check that went both ways is a defect with a timing, order or environment input: `harness playbook timeline-rca`. Produces: a run that says yes or no.
3. **Let the human choose.** Show the line and the finding. If they want it done, run the `harness task new` line that was printed. Produces: a task with a date, or a no.
4. **Do it as a change like any other**: one dependency group at a time, the gate after each, a way back.
5. **Rehearse for real.** Run the declared check with the `harness prove` line that was printed. A restore counts when data came back into an empty place and was compared, not when the backup file exists. Produces: the run that settles it.
6. **Declare what only people know**, in `.harness/project.toml` under `[[upkeep]]`: a rehearsal with `every` and `check`, a date with `until`. When another system or another person does the work, let `check` read their result. A change to a declared item is the human's to accept.

## What each layer asks
A layer is where you think from, not how big the work is.
- **P5, one task**: is this alert real, and what do I do now? Whom do I tell if I leave it?
- **P6, a module**: what in my module expires, fills up or breaks by itself? Which of it would nobody notice?
- **P7, a system**: why does this kind keep coming back? Can the system remove it, such as certificates that renew themselves or updates that arrive as pull requests?
- **P8, across teams**: who looks after what several teams share: the base image, the common library, the root certificate? Is that name written down, and do they know?
- **P9, the platform**: what do we keep feeding, what does it cost, and what do we stop? What must no team have to look after on its own?
- **P10, the company**: which skill do we lose if nobody here looks after such a thing any more, and can we live without it?

## Checks
- Did a run or a record show that it is real, rather than its age?
- Does everything left alone have a reason and a date, or an owner?
- After the second time: did I ask what would make this kind impossible?
- Did the rehearsal do the real thing, on something that is not production?

## Anti-patterns
- Updating everything at once because it is old → one group, the gate, then the next.
- Adding a retry to a check that goes both ways → find the input that differs; a retry hides the next defect too.
- Rewriting `check` until it passes, or moving a date without renewing → the list goes quiet and the risk stays.
- Declaring thirty items → a list nobody reads; declare what would hurt.
