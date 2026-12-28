# M3 · No tunnel vision

[简体中文](M3-no-tunnel-vision.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#257](https://github.com/Danceiny/harness/issues/257) |
| Read against | `0491cb0`, 2026-12-24; updated with #257 |

**Nothing notices an agent that works hard on the wrong branch.** The stall rule ends a turn that changes
nothing. An agent that keeps editing is making progress by that measure, whatever it is worth. The counter is
now in the hooks and asks for a one-line checkpoint as a note only: never a refusal. Whether it should refuse
waits on a replay of real session records, which is still open.

## Requirement and scope

Before an agent spends a large share of the time left on one line of attack, it says what the goal is, where
this line stands and which other routes exist. The [benchmark case](../case-hotel-benefits.md) shows the cost
(row 6): one filter matrix was re-run five times while the check that mattered stayed impossible.

Out of scope: judging whether the chosen route is good, and limiting verification time (M2) or waiting time (A9).

## Design

### How it works today

- The priority playbook says to widen before spending more than 30 minutes, or a quarter of the time left, on
  one branch. Nothing checks it.
- `refuse_stop` counts refusals of a stop. It gives up after 3 with no progress, 10 against the same open items
  or 12 in one turn. Progress is a new commit, tree or evidence record (`progress_of`).
- A failed tool call is written to the journal (`tool.failure`) with its error text and a digest of the
  normalized command (`command_digest`, 16 hex characters of SHA-256). Equal commands group together; the
  command text is never stored, and credential shapes are redacted before the digest is taken.

### Target

One counter per session and task, kept in the session record the hooks already write:

| Trigger | Proposed default | Reset by |
|---|---|---|
| The same normalized command failed again | 3 times | A pass of that command, or a checkpoint |
| Time since the last checkpoint | A quarter of the time left at that checkpoint, at least 30 minutes | A checkpoint |

When a trigger fires, the post-tool-failure hook (or the post-tool hook, for the time trigger) adds one
context note asking for one line through `harness checkpoint -m`: the goal, where this branch stands, the
other routes, and `continue` or `park`. A note only — no hook refuses a call or a stop on this account. One
note per run of failures, and one per checkpoint. A checkpoint resets both counters. The numbers are
`[route]` in `engineer.toml` (`same_command_failures = 3`, `checkpoint_fraction = 0.25`, `min_minutes = 30`,
`enabled = true`); they come from the playbook and are starting values, not measurements.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Note first, refusal later | Refuse at once | A long, correct piece of work looks the same to a counter. Refusing it costs more than a missed note |
| Reuse `harness checkpoint` | A new command and record | The handoff log already holds this line, and the next agent reads it |
| Compare normalized commands | Ask a model whether the agent is stuck | A hook runs on every tool call and must stay in milliseconds |

### Failure modes

- **An empty checkpoint resets the counter.** A line without another route is accepted once and counted, so
  `harness retro` can show how often it happens.
- **A command that is meant to fail**, such as a red test in test-first work: a change to the tree between two
  failures does not add to the count.
- **The hook cannot read its record.** It stays silent, as every hook does.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Stall rule and its measure of progress | [hooks.rs](../../rust/src/hooks.rs) | `refuse_stop`, `progress_of`, `stall` |
| Per-session record | [hooks.rs](../../rust/src/hooks.rs) | `SessionState`, `StopState` |
| Failure hook | [hooks.rs](../../rust/src/hooks.rs) | `post_tool_failure` |
| Command digest and route note | [hooks.rs](../../rust/src/hooks.rs) | `normalized_command`, `command_digest`, `note_route_failure`, `failure_hint`, `time_hint`, `route_after_failure` |
| Limits a human can change | [config.rs](../../rust/src/config.rs) | `RouteConfig`, `same_command_failures`, `checkpoint_fraction`, `min_minutes` |
| Checkpoint line in the handoff | [handoff.rs](../../rust/src/handoff.rs) | `checkpoint` |
| The advice | [priority.md](../../rust/data/playbooks/priority.md) | `harness checkpoint` |

### What is left

1. ~~Record a digest of the normalized command with each failure.~~ Done: `tool.failure` carries
   `command_digest`; equal commands share it and the secret-bearing command text is not written.
2. ~~Add the counter and the note.~~ Done: the counter lives in the session record (`RouteState`) and the note
   is context only, never a refusal; the cases below pass with a fixed clock (`rust/src/hooks.rs` unit tests).
3. Replay on real session records and publish the false-alarm rate. Only then decide on a refusal. A first
   replay over 337 Claude Code session records is recorded under "What was run" below; it is one machine's
   records, not a labelled sample, so it is a start and not a published rate.
4. Wire `PostToolUseFailure` where the host supports it. Done for Claude Code (`hooks/hooks.json` and
   `CLAUDE_EVENTS`); ZCode leaves it unwired, and Codex has no failure event.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed detours | Labelled detours with no note, over all labelled detours | 20% or less |
| False alarms | Notes on work a reviewer calls right, over all notes | 20% or less, before any refusal |
| Hook time added | p95 of the post-tool-failure hook with and without the counter | 50 ms or less (hard cap; the 1 ms target is still the aim) |

### Cases

| Case | Expected |
|---|---|
| One command fails three times, nothing changed in between | One note, naming the command |
| The same test fails three times with an edit before each run | No note |
| 40 minutes on one branch, 2 hours left at the last checkpoint | One note |
| 40 minutes on one branch, 3 days left | No note |
| No task in hand, or no deadline | The 30-minute floor never fires alone; repeated failures still do |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the three unit tests of the stall rule
(`pushing_against_the_same_wall_with_no_work_in_between_ends_in_a_stall_not_a_loop`,
`work_between_stops_keeps_the_gate_closed`, `a_human_message_starts_a_new_stretch`) passed. The second one is
also the evidence for the gap: six stops with an edit before each never end in a stall.

On 2026-12-28 on macOS, with #257 implemented: the unit tests in `rust/src/hooks.rs` cover every case above
with the pinned clock (`HARNESS_NOW`) — `the_same_command_failing_three_times_without_an_edit_gets_one_route_note`,
`a_failing_test_with_an_edit_before_each_run_gets_no_route_note`,
`a_pass_or_a_checkpoint_resets_the_failure_run`, `a_failure_records_a_command_digest_and_never_the_secret_command`,
`time_since_the_last_checkpoint_against_the_time_left_gets_a_note_when_it_is_due`,
`forty_minutes_with_three_days_left_gets_no_time_note`, `no_deadline_never_gets_a_time_note`,
`without_a_task_repeated_failures_still_note_and_time_never_fires_alone`, and
`the_route_counter_adds_less_than_fifty_milliseconds_to_the_failure_hook` (p95 of the hook's CPU time
with the counter on minus off: **1.4 ms** on a scratch repository, under the 50 ms cap; wall-clock time on a
busy machine was dominated by load and is not used). The replay script and its output are under
`experiments/m3-route-replay/`.

A replay over 337 Claude Code transcripts on one machine (2026-12-27/28), counting only distinct tool calls
and only `is_error` results (Bash failures 1,760, edits 11,379): the repeated-command trigger fired **0**
times — no command failed three times in a row without an edit in between. The first pass that did not
deduplicate tool results reported 5 notes, all from the same tool call echoed 3–4 times in the transcript
(interrupted or denied calls); deduplicating by `tool_use_id` removes every one. The time trigger was not
replayed: the transcripts carry no task deadline or checkpoint, so the ratio could not be computed.

### What this cannot show

No detour has been labelled yet, so there is no baseline for either rate. The replay above is one machine's
records with no reviewer labels: zero notes is evidence that the repeated-command trigger is quiet, not
evidence that it is right. A counter sees repetition and time. It does not see a wrong goal pursued at a good
pace. The time trigger's 30-minute floor has not been exercised on real sessions.

## Open questions

- Should a session without a deadline get a time trigger at all? Proposed: no, only the failure trigger.
