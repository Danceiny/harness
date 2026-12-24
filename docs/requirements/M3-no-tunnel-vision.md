# M3 · No tunnel vision

[简体中文](M3-no-tunnel-vision.zh-CN.md)

| | |
|---|---|
| Status | **advice** |
| Release | 0.4 |
| Tracked by | [#257](https://github.com/Danceiny/harness/issues/257) |
| Read against | `0491cb0`, 2026-12-24 |

**Nothing notices an agent that works hard on the wrong branch.** The stall rule ends a turn that changes
nothing. An agent that keeps editing is making progress by that measure, whatever it is worth. The plan is a
counter in the hooks and a one-line checkpoint, shown as a note first and made a refusal only if replay
shows it is right.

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
- A failed tool call is written to the journal with its error text, but not with the command, so the same
  command failing three times cannot be told from three different failures.

### Target

One counter per session and task, kept in the session record the hooks already write:

| Trigger | Proposed default | Reset by |
|---|---|---|
| The same normalized command failed again | 3 times | A pass of that command, or a checkpoint |
| Time since the last checkpoint | A quarter of the time left at that checkpoint, at least 30 minutes | A checkpoint |

When a trigger fires, the next hook that may speak asks for one line through `harness checkpoint -m`:
the goal, where this branch stands, the other routes, and `continue` or `park`. The numbers come from the
playbook. They are starting values, not measurements.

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
| Limits a human can change | [config.rs](../../rust/src/config.rs) | `max_blocks_without_progress`, `max_blocks_same_gaps` |
| Checkpoint line in the handoff | [handoff.rs](../../rust/src/handoff.rs) | `checkpoint` |
| The advice | [priority.md](../../rust/data/playbooks/priority.md) | `harness checkpoint` |

### What is left

1. Record a digest of the normalized command with each failure. Done when three failures of one command are one
   group in the journal, and no command text with a secret is written.
2. Add the counter and the note. Done when the cases below pass with a fixed clock.
3. Replay on real session records and publish the false-alarm rate. Only then decide on a refusal.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed detours | Labelled detours with no note, over all labelled detours | 20% or less |
| False alarms | Notes on work a reviewer calls right, over all notes | 20% or less, before any refusal |
| Hook time added | p95 of the post-tool hook with and without the counter | 1 ms or less |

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

### What this cannot show

No detour has been labelled yet, so there is no baseline for either rate. A counter sees repetition and time.
It does not see a wrong goal pursued at a good pace.

## Open questions

- Should a session without a deadline get a time trigger at all? Proposed: no, only the failure trigger.
