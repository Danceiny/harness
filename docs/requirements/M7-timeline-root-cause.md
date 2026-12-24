# M7 · Time-series analysis: timeline, correlation, root cause

[简体中文](M7-timeline-root-cause.zh-CN.md)

| | |
|---|---|
| Status | **advice** |
| Release | 0.4 |
| Tracked by | [#188](https://github.com/Danceiny/harness/issues/188) |
| Read against | `0491cb0`, 2026-12-24 |

**Harness keeps the times and leaves the timeline to the agent.** Every run and every event has a UTC timestamp, yet
no command puts them side by side, and a root-cause report may name any cause it likes. The plan has two parts: one
read-only command that merges what is on record and shows the holes, and a small list of hypotheses that a report must
draw from.

## Requirement and scope

When something broke, the agent first orders what happened on one clock. Then it treats each candidate cause as a
hypothesis and tries to disprove it. The report names only a cause that survived, and says what is still unknown.

Out of scope: collecting logs from production systems, alerting, and finding the cause automatically.

## Design

### How it works today

- Each recorded run has a start time, a duration, a commit, an exit code and a task. An index line per run makes them
  cheap to list. The journal has one timestamped line per event, across tasks. Both write UTC.
- The project's own operations run through harness are recorded as evidence. A deploy started elsewhere is not known.
- Runs older than the retention period are removed together with their index lines, and nothing marks the hole.
- The decision ledger beside a task records what was tried, with a verdict and an evidence id. The stop gate refuses a
  pending verdict or a kept one without evidence. It is about changes, not about causes.
- The playbook and the `rca` template ask for a timeline and falsified hypotheses. Nothing reads the result.

### Target

A timeline command, read-only, for one task or one time window:

```text
2027-01-10 (UTC)     code              runs                     deploy            logs
09:41                4f2c91a retry=3
10:02                                                          v812 to prod
10:05–10:40                                                                       no data
10:41                                  E-…a1b2c3 FAIL(1) e2e
```

- **Tracks**: commits from git, runs from the evidence index, events from the journal, and imported files of deploys,
  configuration changes or logs. Every entry points back to its source.
- **One clock**: UTC. An imported file must state its time zone. A known clock difference is written on the track.
- **Holes are shown.** A track without data for a period says `no data`. It never reads as "nothing happened".

Hypotheses are rows beside the task, only ever added to: statement, prediction, status, evidence. Open becomes
confirmed only with evidence that the symptom follows the cause, for example one run with it and one without. Order in
time alone is refused as proof. Refuted needs the run or record that contradicts the prediction.

The check on a root-cause report reads the section on the root cause. It must cite a confirmed hypothesis. Anything
else belongs under what is still unknown.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Read existing records at the time of asking | A new event store | Nothing to keep in step, and no second copy of the truth |
| Import files for deploys and logs | Connect to each platform | Platforms differ per company. A file with times is something every one can produce |
| Hypotheses in their own ledger, built like the decision ledger | Reuse `keep` and `discard` | A kept change is not a proven cause. Mixing them would let one stand for the other |
| Check that the citation exists and is confirmed | Judge the reasoning with a model | The first is exact. The second belongs to a reviewer |

### Failure modes

- **Clocks disagree.** Order within the known difference is shown as unknown, not guessed.
- **History was rewritten.** The commit time changes on a rebase. The entry shows both author and commit time when they
  differ.
- **A hypothesis is marked confirmed with an unrelated passing run.** The run must belong to the task, and its command
  is shown next to the prediction, so a reader can see the mismatch.
- **The cause is never found.** The report passes with an empty root cause and the unknowns listed. A gate that demands a
  cause gets an invented one.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Runs with times, commit and task | [evidence.rs](../../rust/src/evidence.rs) | `started`, `duration_s`, `index_rows` |
| Events in order | [journal.rs](../../rust/src/journal.rs) | `log`, `tail`, `all` |
| A ledger with verdicts, to copy | [decisions.rs](../../rust/src/decisions.rs) | `record`, `problems`, `PENDING` |
| Removal after the retention period | [evidence.rs](../../rust/src/evidence.rs) | `purge`, `expired` |
| The report skeleton | [rca.md](../../rust/data/templates/rca.md) | `Hypotheses`, `Root cause` |
| The method | [timeline-rca.md](../../rust/data/playbooks/timeline-rca.md) | `Write each candidate's prediction` |

### What is left

1. The merged timeline from git, evidence and journal. Done when a fixed set of records gives the same text twice, in the
   right order, with sources.
2. Import of a deploy or log file with a stated time zone, and holes shown. Done when a file without a zone is refused.
3. The hypothesis ledger and its rules. Done when time order alone cannot confirm.
4. The report check. Done when a root cause that cites an open or refuted hypothesis fails.
5. Replay of one real incident with private details removed.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Order | Pairs of neighbouring events in the right order against a hand-made timeline, over all pairs | 100% where clocks are known |
| Lost events | Events on the hand-made timeline that are neither shown nor covered by a `no data` mark | 0 |
| Unproven causes | Reports with a cause that a reviewer finds unproven and the check let through, over all reports | 10% or less |
| Time to the first correct cause | Minutes from the first look to the confirmed cause, with and without the command, same incident | Reported |

### Cases

| Case | Expected |
|---|---|
| A commit at 09:41 +08:00 and a run at 01:50 UTC | The commit comes first |
| No deploy file imported | The deploy track says `no data` for the whole window |
| Evidence older than the retention period was removed | The runs track says `no data` before that day |
| Hypothesis: "the deploy came first, so it did it" | Stays open |
| Errors began before the deploy | The deploy hypothesis is refuted, with the record that shows it |
| The report's root cause cites a refuted hypothesis | The check fails |
| The report has no cause and lists 2 unknowns | The check passes |

### What was run

On 2026-12-24, at `0491cb0` on Linux: 24 unit tests of `evidence`, 5 of `decisions` and the 2 of `journal`
passed, among them `events_are_kept_in_order_and_read_back_newest_last`, `keep_without_evidence_is_a_problem` and
`purge_removes_only_expired_days_and_their_index_lines`. They cover the raw material. The timeline, the hypothesis
ledger and the report check are not built.

### What this cannot show

No incident has been replayed, so it is not known whether a merged timeline shortens an investigation. A check on
citations cannot tell a good experiment from a poor one.

## Open questions

- Should an investigation task be refused at the stop without a checked report? Proposed: only when the task says so in
  its Definition of Done.
