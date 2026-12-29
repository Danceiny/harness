# M7 · Time-series analysis: timeline, correlation, root cause

[简体中文](M7-timeline-root-cause.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#188](https://github.com/Danceiny/harness/issues/188) |
| Read against | `6fcd998` with the change for #188, 2026-12-25; access logs and old syslog 2026-12-28 |

**One command puts what is on record on one clock and shows the holes, and a report may only name a cause that two runs
confirmed.** One past incident of this repository has been replayed with it. Nobody has investigated a new one with it, so
whether it saves time is not known.

## Requirement and scope

When something broke, the agent first orders what happened on one clock. Then it treats each candidate cause as a
hypothesis and tries to disprove it. The report names only a cause that survived, and says what is still unknown.

Out of scope: collecting logs from production systems, alerting, and finding the cause automatically.

## Design

### How it works today

`harness timeline`, read-only, for one task or one window, prints one row per event:

```text
| Time (UTC)          | Track  | What happened              | Source         |
| 09:00:00 – 10:02:00 | deploy | **no data**                |                |
| 09:41:00            | code   | retry=3                    | commit 4f2c91a |
| 10:02:00            | deploy | v812 to prod               | deploys.csv:1  |
| 10:05:12 – 10:40:00 | logs   | **no data**                |                |
| ~10:41:00           | runs   | FAIL(1) 3.2 s `make e2e`   | E-…            |
```

- **Tracks**: commits from git, runs from the evidence index, events from the journal, and imported files under a name of
  your choice. `deploy`, `config` and `logs` are always listed, so a kind nobody imported is seen to be missing.
- **Times as files write them**: ISO 8601 and RFC 3339, seconds or milliseconds since 1970 in JSON lines, the access
  log of nginx and Apache (`[10/Jan/2027:09:41:00 +0800]`, as it is written), and the old BSD syslog form
  (`Jan 10 09:41:00 host prog: …`). The last names neither zone nor year: the zone must be stated, and the year is
  the one in which the file was last written, or the year before for a month later than that; the note under the
  table says so.
- **One clock**: UTC. A file whose times name no zone is refused until `--zone` states it. `--skew` gives a clock's known
  difference, and two rows of different tracks within it are marked `~`: which came first is not known.
- **Holes are shown.** A track says `no data` before its first record and after its last. Runs removed after the
  retention period took their index lines with them, so the runs track begins at the oldest line left. A log with 20 lines
  or more also has a hole where it is silent ten times longer than usual, and for at least a minute.

`harness hypothesis` keeps the possible causes beside the task, only ever added to: a statement and what it predicts, then
what settled it.

- **Confirmed** takes two recorded runs of the task, one with the cause and one without, whose outcomes differ and which
  differ in command, commit or what `--on` named. Order in time is refused as proof, and so are two runs that differ in
  nothing.
- **Refuted** takes a run or a record that contradicts the prediction. A refuted hypothesis stays refuted.

A stated root cause cites a confirmed hypothesis or says `Unknown:`. `harness report lint` checks that in a report, and
the Definition-of-Done item `cause` in the handoff of an incident or of a task with hypotheses.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Read existing records at the time of asking | A new event store | Nothing to keep in step, and no second copy of the truth |
| Import files for deploys and logs | Connect to each platform | Platforms differ per company. A file with times is something every one can produce |
| Hypotheses in their own ledger, built like the decision ledger | Reuse `keep` and `discard` | A kept change is not a proven cause. Mixing them would let one stand for the other |
| Check that the citation exists and is confirmed | Judge the reasoning with a model | The first is exact. The second belongs to a reviewer |

### Failure modes

- **Clocks disagree.** Order within the known difference is shown as unknown, not guessed.
- **History was rewritten.** A commit stands at its commit time, and shows when it was written if that differs by more
  than a minute.
- **A hypothesis is marked confirmed with an unrelated passing run.** The run must belong to the task, and its command
  is shown next to the prediction, so a reader can see the mismatch.
- **The cause is never found.** The report passes with an empty root cause and the unknowns listed. A gate that demands a
  cause gets an invented one.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The timeline: tracks, zones, holes, unknown order | [timeline.rs](../../rust/src/timeline.rs) | `draw`, `import`, `holes`, `table` |
| Times as files write them | [timeline.rs](../../rust/src/timeline.rs) | `moment`, `access_time`, `syslog_time` |
| The hypotheses and the check on a root cause | [hypotheses.rs](../../rust/src/hypotheses.rs) | `confirm`, `refute`, `problem`, `judge` |
| Runs with times, commit and task | [evidence.rs](../../rust/src/evidence.rs) | `started`, `duration_s`, `index_rows` |
| Events in order | [journal.rs](../../rust/src/journal.rs) | `log`, `tail`, `all` |
| The report skeleton | [rca.md](../../rust/data/templates/rca.md) | `Hypotheses`, `Root cause` |
| The method | [timeline-rca.md](../../rust/data/playbooks/timeline-rca.md) | `Write each candidate's prediction` |
| An incident to replay | [examples/incident](../../examples/incident/README.md) | `commits.tsv`, `ci.csv`, `job.log` |

### What is left

1. Use on a new incident, and the same incident investigated with and without it. Done when the times are published.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Order | Pairs of neighbouring events in the right order against a checked timeline, over all pairs | 100% where clocks are known |
| Lost events | Events on the checked timeline that are neither shown nor covered by a `no data` mark | 0 |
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

On 2026-12-25, on Linux:

- **A replay.** On 2026-12-24 a test went red on this repository's main branch right after a merge. Its commits (at
  `+04:00` and in UTC), CI jobs and job log were put on one clock: 21 of 21 events in order, none lost. The test
  `a_past_incident_comes_back_in_order_and_only_a_confirmed_cause_passes` repeats it through the binary.
- **Its cause.** The merge came three minutes before the first failure, and was refuted: its diff holds version numbers
  and the changelog. The race that the fix names was confirmed: 5 of 700 runs of the old test failed, 0 of 700 of
  the fixed one.
- **The cases above**: 4 unit tests of `timeline` and `hypotheses`.

On 2026-12-28, on Linux: `an_access_log_and_an_old_syslog_are_read_as_they_are` imports nginx's combined format as it
writes it, with each request's quotes kept, and an old syslog whose file was last written in January: refused
without a zone, then a January line in that year and a December line in the year before. With the real binary in a
scratch home, `harness timeline --import logs=access.log` put two unchanged access log lines at 01:41:00 and
01:41:05 UTC from their `+0800`. `make verify` passed with every Rust test.

### What this cannot show

The incident was already solved when it was replayed, so this shows that the order is right, not that the command helps to
find a cause. The check sees that the two cited runs differ in the outcome. It cannot tell a good experiment from
a poor one, nor how often a rare failure must be tried: 60 runs of the broken test passed before one failed.

## Open questions

- Should an investigation task be refused at the stop without a checked report? Proposed: only when the task says so in
  its Definition of Done.
