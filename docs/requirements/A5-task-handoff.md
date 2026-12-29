# A5 · A handoff per task, kept current

[简体中文](A5-task-handoff.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.1; the put-down check in 0.2.11, the next-step refusal unreleased, takeover unmeasured |
| Tracked by | [#128](https://github.com/Danceiny/harness/issues/128), [#199](https://github.com/Danceiny/harness/issues/199), [#267](https://github.com/Danceiny/harness/issues/267) |
| Read against | `0491cb0`, 2026-12-24; the put-down check added 2026-12-25; `--next` added 2026-12-26; the next-step refusal 2026-12-28 |

**Every task has a handoff on disk, and its facts are always current; what the agent knows is not checked.** Harness
rewrites the top block from the task record. A checkpoint now records a digest of the content it was written on, and
putting the work down — `harness done`, `harness task pause`, `harness task block` — is refused while the content has
moved on since that note. A task paused or blocked — left for someone else — is also refused while its handoff names no next
step; the command that writes the note writes it (`harness checkpoint --next "<line>"`). How fast another agent takes
over has never been measured.

## Requirement and scope

Another agent, on another tool or model, continues the task without the conversation. It needs the goal, what is open,
what was decided and why, and the next step. The [benchmark case](../case-hotel-benefits.md) had nineteen takeover
handoffs, one of them pasted as 48,000 characters (rows 2 and 10).

Out of scope: moving the record between machines (A6), and the form of references (A7).

## Design

### How it works today

- When a [formal plan](../planning.md) is registered, read the current revision and check its review before acting. Keep the running log in the handoff.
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
3. A task that is not done must have a next step: one line that is not the placeholder. **Built** — `task pause` and
   `task block` refuse while `handoff::next_step_text` finds none (`handoff::missing_next_step`), and say how to write
   it: `harness checkpoint --next "<line>"` puts it first under "## Next steps", above whatever stands there, and
   appends the log line, so one command satisfies both halves of a put-down. `harness done` does not ask for one: a
   finished task has no next step.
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
| Writing the next step | [handoff.rs](../../rust/src/handoff.rs), [work.rs](../../rust/src/commands/work.rs) | `put_next_step`, `checkpoint_with_next`, `--next` in `cmd_checkpoint` |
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
| Task blocked with the placeholder still under "Next steps" | Refused, naming `harness checkpoint --next`; built |
| `harness checkpoint --next "<line>"` on a fresh handoff | The line stands first under "Next steps", the log line is appended, the brief says `Next: <line>`; built |
| A second `--next` over a hand-written list | The new line goes first, nothing of the list is lost; built |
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

On 2026-12-26, on Linux, with `--next` in: `make verify` was green on the tree that merges this change with
`0c32b29` — **1743 of 1743 unit tests, 88 of 88 parts, 0 failed**, the `golden` and `docs` parts among them. The
merged tree is the one that counts: two branches that each pass alone have not tested the tree that merges them, and
this was re-gated against main five times as main moved (`6d28817`, `c220a55`, `b067fcf`, `9ae4353`, `0c32b29`), the
last three of them after the `heading_at` fix below, which reaches four functions beyond `--next` itself. The option
landed in [#401](https://github.com/Danceiny/harness/pull/401) at the figure for `c220a55`, with the bug the fix
below takes out, and the heading fix in
[#402](https://github.com/Danceiny/harness/pull/402); what review of #402 found is in the paragraph after next. Eight unit tests hold the option
(`handoff::tests::next_writes_the_first_line_of_the_section_and_logs_as_before`,
`next_goes_above_what_somebody_already_wrote_there`, `next_is_one_line_however_it_was_typed`,
`next_brings_back_a_deleted_section`, `next_keeps_the_line_endings_of_a_file_saved_with_crlf`,
`a_checkpoint_without_next_leaves_the_section_alone`,
`commands::work::tests::test_checkpoint_next_writes_the_first_line_of_the_next_steps_section` and
`test_checkpoint_next_without_a_line_is_refused`), and two recorded cases hold what the binary prints and writes
(`tasks-v1/checkpoint-next`, `tasks-v1/checkpoint-next-empty`, each snapshotting `HANDOFF.md`). With the real binary
in a scratch home: `harness brief` reports the written line as `Next:`, `harness handoff --check` passes, and
`harness done` closes a task whose note was written with `--next`.

**What using it on a real task found.** The option was then used on a task of this repository whose own goal named
"## Next steps" — and wrote the step into `**Goal** — …` inside the managed block, leaving the real section on its
placeholder, because the heading was located by substring and the block quotes the task. The brief reported the step
all the same, from the same wrong place, hiding that nothing had been written where it counts. `handoff::heading_at`
now takes the heading only on its own line below `META_END`, and `next_step_text` and the three other section writers
(`insert_before_log`, `insert_after_heading_block`, `replace_section_placeholder`) read it through the same function,
so writer and reader cannot disagree about which heading they mean.
`handoff::tests::next_is_not_fooled_by_the_managed_block_naming_the_section` holds it, and was run against the
unfixed writer first, where it fails.

**What review of that fix found.** Making the match strict made it brittle in one place the tests did not reach: a
heading line carrying a trailing blank stopped matching, so the reader answered with no next step where a person had
written one, and `put_next_step` fell through to the fallback and invented a second "## Next steps" beside theirs.
Both were reproduced with the real binary before the fix (`harness brief` printed no `Next:` line at all; the file
held two headings) and after it (the step visible, one heading, its trailing blank kept). A heading now matches when
its line is the heading once trailing blanks are taken off, and the fallback leaves the blank line the file keeps
before the log. `a_heading_with_a_trailing_blank_is_still_that_heading` and
`the_invented_section_keeps_the_blank_line_before_the_log` hold them, and both fail against the matcher as it was.
The same `start + heading.len()` arithmetic dropped a trailing blank in `replace_section_placeholder`, which rebuilt
from `text[..body_start]`; it now steps past the blanks the heading line carries, as `put_next_step` does, and
`filling_a_section_keeps_the_heading_line_as_it_was_written` holds it. Why it sat there unnoticed is worth keeping now
that it is fixed: its one caller is `seed_inquiry_context`, which calls `refresh_at` first, and `refresh_at` writes the
template **only when the file is not there** — an existing one is kept and only its meta block replaced. So a blank
could reach it from a `HANDOFF.md` already on disk whose task id a new child repeats. That one `if` is also why the
first reason given for leaving this alone — that harness writes these headings itself, so they never carry a blank —
was wrong: a heading in a file already on disk is not one harness just wrote. `insert_after_heading_block` shares the
arithmetic but not the defect: it copies `text[..end]`, with `end` at the next `\n## `, so a trailing blank stays
inside the prefix it preserves.

**And every reader finds its heading the same way now**, which is what target 3 will stand on: the section excerpt, the
log lines and the owner map each go through `heading_at`, and `harness checkpoint` decides whether a handoff *has* a
log heading by that rule rather than by those words appearing anywhere in the file. The excerpt reader is how several
Definition-of-Done items ask whether a section was written. Counted on `a458d42`: **nine predicate sites in five
modules** — `debt.rs:150`, `fundamentals.rs:556`, `lifecycle.rs:143`, `requirements.rs:157` and five `Experience`
rows in `growth.rs` — with a sixth `Experience` row, the cross-organisation one at `growth.rs:250`, gated on
`owner_map_names`, which is another of the readers this change touches. Two of the nine loop over a list of headings (`lifecycle` over rollout and rollback,
`fundamentals` over nine named sections), so they answer more questions than they have lines. Five further call sites
only show the text (`takeover.rs` twice, `tasks.rs:2343`, `review.rs:514`, and `growth.rs:96`). So a task whose own goal or acceptance named a section satisfied the item it had
asked for out of the managed block's quotation of itself — a goal reading ``write `## Scope` in the handoff`` counted
as a Scope section nobody had written, and the reader returned the block's own text as that section's prose.
`a_section_a_task_only_names_does_not_count_as_written`, `an_excerpt_comes_from_the_section_not_from_a_mention_in_the_managed_block`,
`the_log_is_read_from_its_own_heading_not_from_a_mention_of_it`,
`the_owner_map_is_read_from_its_own_heading_not_from_a_mention_of_it` and
`a_checkpoint_writes_a_log_heading_the_block_only_mentions` hold these, and each fails against the readers as they
were. On 2026-12-26, on Linux, that tree — the readers' change merged with `924e395` — was green at
**1749 of 1749 unit tests, 88 of 88 parts, 0 failed**, six more tests than the run above and the same 88 parts.
**What it does not reach**: no golden case records it, because the difference shows only for a task whose own words
name a section, and nothing in the corpus does; and the gate runs on Linux alone. **What this gate did not exercise**: target 3's
refusal, which is not in the tree — the 14-of-82 figure below is still the only measurement of what switching it on
costs, and it was taken on 2026-12-25, not on this tree.

On 2026-12-28, on Linux, with target 3's refusal switched on: `make verify` passed with every Rust test. Switching it
on turned seven parts red, the same thing in each — a fixture that pauses or blocks without a next step: seven
recorded cases of `golden_tasks_v1` and `golden_hooks_v1`, and `att_01`, `att_02`, `judge`, `scn_06`, `time_limits`,
`lanes` and `rsi_reverify` (one holdout check of RSI-011). Each now writes the step with `harness checkpoint --next`
before it pauses or blocks; no assertion was dropped. A new recorded case, `tasks-v1/block-without-a-next-step`,
holds the refusal (exit 2, the task stays active), and the command tests of pausing and blocking assert it before
they write the step.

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
- How should the next step be written, so target 3 can be a refusal? **Settled and built**: `--next` on
  `harness checkpoint` writes the first line of "## Next steps" and appends the log line as it does today, so one
  command satisfies both halves of the put-down check. Two sub-questions the requirement did not settle were decided
  on the repository's own grain, that what a person wrote is kept: a line already under the heading is **not**
  replaced — the new line goes above it, since the section is ordered and its first line is the next step — and the
  template's own italic line is taken out, because it is the template's and not the writer's. `--next ""` is refused
  rather than ignored: an empty line would satisfy a check that exists to make somebody write one.
- Should writing a next step be enough on its own, without `-m`? Not decided, and not needed: `--next` is an option
  on the command that writes the note, as the requirement proposed, so the log line is written either way.
