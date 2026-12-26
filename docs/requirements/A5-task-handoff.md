# A5 · A handoff per task, kept current

[简体中文](A5-task-handoff.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.1; the put-down check in 0.2.11, takeover unmeasured |
| Tracked by | [#128](https://github.com/Danceiny/harness/issues/128), [#199](https://github.com/Danceiny/harness/issues/199), [#267](https://github.com/Danceiny/harness/issues/267) |
| Read against | `0491cb0`, 2026-12-24; the put-down check added 2026-12-25 |

**Every task has a handoff on disk, and its facts are always current; what the agent knows is not checked.** Harness
rewrites the top block from the task record. A checkpoint now records a digest of the content it was written on, and
putting the work down — `harness done`, `harness task pause`, `harness task block` — is refused while the content has
moved on since that note, or while a task somebody else picks up has no next step. How fast another agent takes over
has never been measured.

## Requirement and scope

Another agent, on another tool or model, continues the task without the conversation. It needs the goal, what is open,
what was decided and why, and the next step. The [benchmark case](../case-hotel-benefits.md) had nineteen takeover
handoffs, one of them pasted as 48,000 characters (rows 2 and 10).

Out of scope: moving the record between machines (A6), and the form of references (A7).

## Design

### How it works today

- `HANDOFF.md` sits beside the task record in the engineer's home. Saving a task rewrites the block between two
  markers (`render_meta`): state, deadline, repositories, goal, blocker, items and their verdicts. Text below the
  block is kept byte for byte.
- Below it are four sections, then a dated log. `harness checkpoint -m` appends one line to the log.
- The `handoff` item of the Definition of Done runs `check`: the file exists, its references are portable, and
  something was recorded since creation.
- The session brief gives the path and the first line under "Next steps". A resumed or compacted session is told to
  trust the handoff over its memory. Before compaction, Claude Code is told to keep the task id and the path.

**The gap, as it stood.** In a scratch repository, one checkpoint was written, then a file was changed and
committed. `harness handoff --check` still answered "current and portable". It is the put-down commands that now
refuse, not that check: see "What exists" below.

### Target

1. A checkpoint also stores a digest of the content it was written on. Only the digest, no file names. **Built**
   (`handoff::content_digest`, kept in `handoff-content.json` beside the record).
2. At `harness done`, at a bundle export, and when a task is paused or blocked, the item passes only if the content
   has not changed since, or changed only by being committed. **Built** — a refusal at `done`, `task pause` and
   `task block`; a warning at the export, which still writes the bundle.
3. A task that is not done must have a next step: one line that is not the placeholder. **Not built**, and not for
   want of the reader: `handoff::next_step_text` knows what the section says, and refusing was tried. Nothing writes
   that line — `harness checkpoint -m` appends to the log, not to "## Next steps" — so the refusal was one a pause
   could not satisfy except by hand-editing `HANDOFF.md`, and it turned fifteen recorded cases of the golden corpus
   red for that reason alone. It needs a way to write the line first (an option on `harness checkpoint` that writes it, or the section
   written from the checkpoint message): a command-line change, with its own help, documentation and recordings.
4. At an ordinary stop, a stale note is a remark, not a refusal. The agent is still working. **Built** — the Stop
   hook says it with `Note:` and the `handoff` item of the Definition of Done is unchanged, so `harness verify`
   mid-work is not held up.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Compare content, not time | Refuse a note older than an hour | An hour without changes makes nothing stale; five minutes with changes may |
| Strict only when work is put down | Ask for a note after every edit | A note per edit is noise, and noise is what the next reader skips |
| One file, two parts | A separate structured record of decisions | The next agent reads one page. The structured facts are in the task record already |

### Failure modes

- **An empty note.** "Updated" satisfies a digest. Only a takeover test shows whether a note helps.
- **A last small fix after the note.** One more checkpoint is needed at `done`. That cost must be counted.
- **A changed file outside Git.** The digest cannot see it and the note passes as current.
- **Two sessions write at once.** A lock keeps both log lines; this works today.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Managed block, log, check | [handoff.rs](../../rust/src/handoff.rs) | `render_meta`, `refresh`, `checkpoint`, `check`, `untouched` |
| Content digest and the put-down check | [handoff.rs](../../rust/src/handoff.rs) | `content_digest`, `recorded_content`, `next_step_text`, `put_down_problems` |
| Where it is refused | [work.rs](../../rust/src/commands/work.rs) | `handoff_put_down_refusal` in `cmd_done`, `cmd_task_pause`, `cmd_task_block` |
| Where it is only said | [bundle.rs](../../rust/src/bundle.rs), [hooks.rs](../../rust/src/hooks.rs) | `prepare_export` warnings, the Stop hook's `Note:` |
| Acceptance item | [tasks.rs](../../rust/src/tasks.rs) | `The handoff is current and portable` |
| What the next session sees | [brief.rs](../../rust/src/brief.rs) | `next_step`, `trust the handoff` |
| What must survive compaction | [hooks.rs](../../rust/src/hooks.rs) | `pre_compact` |
| Work order that points to it | [route.rs](../../rust/src/route.rs) | `work_order` |
| Shape of a brief for others | [context-brief.md](../../rust/data/templates/context-brief.md) | `# Context brief` |

### What is left

1. Takeover by a second executing agent in a separate place, without inheriting old verdicts:
   [#128](https://github.com/Danceiny/harness/issues/128), planned and not started.
2. Takeover time, at least five times, median and worst: [#199](https://github.com/Danceiny/harness/issues/199).

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Takeover time | New session starts, until it states goal, open items and next step correctly | 3 minutes or less, median of 5 or more |
| Stale at put-down | Tasks put down with content newer than the last note, over tasks put down | 0 once built |
| Questions back | Questions to the human the handoff should have answered, per takeover | 0 |
| Extra notes | Checkpoints written only to satisfy the check, over all checkpoints | 20% or less |

### Cases

| Case | Expected |
|---|---|
| New task, nothing recorded | The item fails; built |
| One checkpoint, then the code changes, then `harness done` | Fails: the note describes older content; built |
| One checkpoint, then only a commit of that content | Passes; built |
| Task blocked with the placeholder still under "Next steps" | Fails; **not built** — see target 3 |
| Someone deletes the managed block | It comes back under the title; built |
| A second agent opens the task in a fresh copy | It names goal, open items and next step without asking |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 25 tests selected by `handoff::` and `golden_tasks_v1` passed. The gap above
was seen with the real binary. In the same scratch setup, a second engineer's home imported the task into a clone at
another path, and the handoff check passed there.

On 2026-12-25, on Linux, with the put-down check in: the 38 tests selected by `handoff::` pass, and three
command-level tests hold the three put-down commands — `test_done_is_refused_while_the_handoff_describes_earlier_code`,
`test_pausing_is_refused_while_the_handoff_describes_earlier_code` and
`test_blocking_is_refused_while_the_handoff_describes_earlier_code`. Each was run against `01eeaf0` first, where all
three fail: `harness done`, `task pause` and `task block` all go through with a note written on code two commits old.
A fourth, `test_pausing_without_the_humans_word_still_says_so_first`, holds the order: pausing an active task is the
human's call, and this check never speaks over that refusal.

The next-step refusal of target 3 was written and then taken out. With it in, `make verify` was 1676 of 1676 unit
tests with 14 of 82 parts red: seven recorded cases of `golden_tasks_v1` (every `pause` and `block` case), eight of
`golden_hooks_v1` (the Stop hook's remark), and `lanes`, `att_01`, `att_02`, `org03` and `rsi012`. Every one of them
was the same thing: a fixture that pauses or blocks a task without a line under "## Next steps", which is what every
fixture does, because no command writes one.

Two earlier experiments touch this. In [RSI-008](../../experiments/rsi-008/README.md) (2026-12-22) a resumed headless
session passed in 8 of 12 runs with the default brief and in 11 of 12 with a trimmed one. A pass means that all four
must-know items were answered correctly and the brief itself had dropped none.
In [ECO-02](../../experiments/eco-02/README.md) a scripted replay let one worker finish what another had
started, through a task bundle.

### What this cannot show

RSI-008 resumed the same session with one model and synthetic tasks, so it measures recall, not a takeover by a
stranger. No takeover has been timed. The digest check is a design.

## Open questions

- Should the check at export be a refusal or a warning? **Settled: a warning**, since a person may export a task
  exactly because the agent that knew it is gone.
- A note written on content nobody digested — a record from before this existed, a workspace that is no repository —
  is not called stale: there is nothing to compare, and nothing to compare is not a change. That is the conservative
  reading, and it means the check can be stepped around by never running `harness checkpoint`. The `handoff` item of
  the Definition of Done still asks that something was recorded, so a task cannot close with no note at all; whether
  a note with no digest should itself be refused is not decided.
- How should the next step be written, so target 3 can be a refusal? Proposed: a `--next` option on
  `harness checkpoint` that writes the first line of "## Next steps" and appends the log line as it does today, so
  one command satisfies both halves of the put-down check.
