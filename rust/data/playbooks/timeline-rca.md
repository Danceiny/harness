---
name: timeline-rca
title: Timeline-First Root-Cause Analysis
load_when: investigating an incident, regression, flaky test or unexplained behavior, answering why something happened, or writing a root-cause report
---
# Timeline-First Root-Cause Analysis

Build one ordered timeline before you hold a theory. Treat every candidate cause as a hypothesis that predicts something checkable, try to falsify it, and label every claim confirmed, inferred, unknown or ruled out.

## Method
1. **Mitigate first if users are still harmed**: take the reversible step (rollback, flag off, drain the bad node), but snapshot logs, versions, configs and affected IDs before changing state. Produces: mitigation note and evidence snapshot.
2. **Pin the symptom**: what was observed, by whom, where, first and last seen, with exact timestamps converted to UTC. Produces: symptom statement with a UTC window.
3. **Build the timeline.** Collect deploys, config and flag changes, migrations, alerts, logs, user actions, retries, callbacks and webhooks, cron runs and third-party incidents into one table, `time (UTC) | source | event | evidence pointer`, sorted, noting each source's original timezone and any clock skew. `harness timeline --since <time> --until <time> --import deploy=<file> --import logs=<file>` merges commits, recorded runs, events and exported files on one clock; `no data` in it means nobody looked, not that nothing happened. Produces: timeline in the handoff, `## Timeline`.
4. **Mark the first anomaly** and list what changed just before it: code, config, data, traffic, dependencies. Add the usual suspects: expired certificates or credentials, full disks, exhausted quotas or rate limits, clock or daylight-saving changes, a provider's incident. Produces: candidate list.
5. **Write each candidate's prediction**: "if X caused it, we should see P and not Q". Check first the prediction most able to kill it: errors that began before the deploy rule out the deploy; failures only on nodes running config v2 implicate the config. Keep them with `harness hypothesis add "<X caused it>" --predicts "<P and not Q>"`, and settle one with `harness hypothesis refute H1 --by "<run or record>"` or `harness hypothesis confirm H2 --with <E-… with X> --without <E-… without X>`. What cannot be tested stays open. Produces: `harness hypothesis list`.
6. **Label every claim.** Never present an inference as a fact. Produces: labelled claims.
   - Confirmed: observed directly, with a pointer.
   - Inferred: follows from confirmed facts; the reasoning is written out.
   - Unknown: not yet checked; name the check that would settle it.
   - Ruled out: a prediction failed; give the pointer.
7. **Reproduce before fixing**: a test, script or replay of the real request that fails the same way, run with `harness prove --label repro -- <command>`. If it cannot be reproduced, say so and name the evidence that stands in. Produces: repro evidence id.
8. **Trace to the root**: keep asking why until you reach a cause in your control (code, config, process) whose removal prevents the whole class. Stop when (a) a confirmed cause explains the start, the end and the scope (why these users or nodes and not others), or (b) the time box ends; then report what is confirmed, what is unknown, and the next check. Under `## Root cause` cite the confirmed hypothesis (`H2`), or write `Unknown:`; `harness report lint` refuses a cause that is open or refuted. Produces: root-cause statement with its evidence level.
9. **Fix and prove**: the regression test fails before the fix and passes after, both runs through `harness prove`, the second on the final tree. Produces: two evidence ids.
10. **Sweep for siblings**: search the codebase for the same pattern (the same missing timeout, query shape or API misuse); fix each or file it. Produces: sibling list with status.
11. **Record the lesson**: `harness lesson add "<what happened; the rule that prevents it>"`. If `harness lesson list` already shows it, mark the recurrence (`harness lesson add --same <L-id>`). The rule was in front of whoever did it: make it a check, `harness lesson promote <L-id> --check "<command that fails when it happens>"`. It was not: write it where the work starts. What needs work gets an owner and a date: `harness task improve "<what will be different>" --in 14d`. Produces: lesson id, rule in its place, promoted check or improvement task.
12. **Report conclusion first**: impact (who, how much, how long), root cause with its evidence level, fix, siblings, open unknowns. Produces: RCA text.

## Checks
- Are all timestamps in UTC, with each source's original timezone noted?
- Does the root cause explain the start, the end and the scope of the symptom?
- Did I try to falsify my favorite hypothesis rather than collect support for it?
- Is every claim labelled confirmed, inferred, unknown or ruled out?
- Does a test reproduce the failure, failing without the fix and passing with it?
- Did I search for the same pattern elsewhere?
- Is the lesson recorded, and its rule in place or made a check if it recurred?

## Anti-patterns
- Theory first, then hunting for supporting logs → build the timeline first.
- "The 10:02 deploy caused it" because it came first → test a prediction, such as errors on nodes that had not yet received the deploy.
- Local time and UTC mixed in one timeline → convert everything to UTC.
- Stopping at the proximate cause ("the query timed out") → ask why it was slow, why the timeout did not degrade, why no alert fired.
- Restarting or rolling back before capturing evidence → snapshot first; if the outage forces speed, note what was lost.
- Fixing the one instance you saw → sweep for siblings.
- Calling it "flaky" and adding a retry → a flake is a bug with a timing input; find it or record it as unknown.
- An RCA that narrates the investigation → conclusion first; the narrative stays in the handoff.
