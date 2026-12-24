# A5 · A handoff per task, kept current

[简体中文](A5-task-handoff.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.1; freshness not scheduled |
| Tracked by | [#128](https://github.com/Danceiny/harness/issues/128), [#199](https://github.com/Danceiny/harness/issues/199), [#267](https://github.com/Danceiny/harness/issues/267) |
| Read against | `0491cb0`, 2026-12-24 |

**Every task has a handoff on disk, and its facts are always current; what the agent knows is not checked.** Harness
rewrites the top block from the task record. Below it, one line written at any time after creation satisfies the
gate for good, whatever happens to the code later. The plan ties the last note to the work it describes. How fast
another agent takes over has never been measured.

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

**The gap.** In a scratch repository, one checkpoint was written, then a file was changed and committed.
`harness handoff --check` still answered "current and portable".

### Target

1. A checkpoint also stores a digest of the content it was written on. Only the digest, no file names.
2. At `harness done`, at a bundle export, and when a task is paused or blocked, the item passes only if the content
   has not changed since, or changed only by being committed.
3. A task that is not done must have a next step: one line that is not the placeholder.
4. At an ordinary stop, a stale note is a remark, not a refusal. The agent is still working.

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
| Acceptance item | [tasks.rs](../../rust/src/tasks.rs) | `The handoff is current and portable` |
| What the next session sees | [brief.rs](../../rust/src/brief.rs) | `next_step`, `trust the handoff` |
| What must survive compaction | [hooks.rs](../../rust/src/hooks.rs) | `pre_compact` |
| Work order that points to it | [route.rs](../../rust/src/route.rs) | `work_order` |
| Shape of a brief for others | [context-brief.md](../../rust/data/templates/context-brief.md) | `# Context brief` |

### What is left

1. The digest and the stricter check ([#267](https://github.com/Danceiny/harness/issues/267)). Done when the stale case below is refused and the commit-only case
   passes.
2. Takeover by a second executing agent in a separate place, without inheriting old verdicts:
   [#128](https://github.com/Danceiny/harness/issues/128), planned and not started.
3. Takeover time, at least five times, median and worst: [#199](https://github.com/Danceiny/harness/issues/199).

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
| One checkpoint, then the code changes, then `harness done` | Fails: the note describes older content; not built |
| One checkpoint, then only a commit of that content | Passes |
| Task blocked with the placeholder still under "Next steps" | Fails; not built |
| Someone deletes the managed block | It comes back under the title; built |
| A second agent opens the task in a fresh copy | It names goal, open items and next step without asking |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 25 tests selected by `handoff::` and `golden_tasks_v1` passed. The gap above
was seen with the real binary. In the same scratch setup, a second engineer's home imported the task into a clone at
another path, and the handoff check passed there.

Two earlier experiments touch this. In [RSI-008](../../experiments/rsi-008/README.md) (2026-12-22) a resumed headless
session passed in 8 of 12 runs with the default brief and in 11 of 12 with a trimmed one. A pass means that all four
must-know items were answered correctly and the brief itself had dropped none.
In [ECO-02](../../experiments/eco-02/README.md) a scripted replay let one worker finish what another had
started, through a task bundle.

### What this cannot show

RSI-008 resumed the same session with one model and synthetic tasks, so it measures recall, not a takeover by a
stranger. No takeover has been timed. The digest check is a design.

## Open questions

- Should the check at export be a refusal or a warning? Proposed: a warning, since a person may export a task exactly
  because the agent that knew it is gone.
