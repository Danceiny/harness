# A8 · A front desk: one conversation, many tasks, every message modelled

[简体中文](A8-front-desk.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#194](https://github.com/Danceiny/harness/issues/194), [#103](https://github.com/Danceiny/harness/issues/103) |
| Read against | `3420c56e` and this change, 2026-12-28 |

**No message gets lost, and the front session can hand tasks to background lanes.** Every message is logged and must be
classified before a turn ends. `harness lane start` gives each task a worktree and a headless agent, queues what exceeds
the limit and reports what the checks say. Taking a task up again prints what the human said about it, what holds for
the whole task first. No live agent or real Orca has run a lane yet.

## Requirement and scope

The human talks to one session. It hands independent tasks to workers in the background, stays free to answer, and
reports what the checks say about each task. Coming back to a task brings back every word the human said about it.

Out of scope: which task comes first ([M1](M1-priority.md)), order between parts of one task
([M13](M13-long-tasks.md)), and which decisions reach the human ([#155](https://github.com/Danceiny/harness/issues/155)).

## Design

### How it works today

- **Messages.** The prompt hook logs each message with an id, its session and its directory. `triage_scoped` stores one of
  seven kinds, the task and a note. The `inbox` item keeps a task open while the session has unclassified ones.
- **Tasks.** Each checkout has one task in hand. In two worktrees of a scratch repository both tasks were active at once, and
  neither saw the other as in hand. A second session in the same checkout is told that no task is in hand.
- **Lanes.** `harness lane start` makes a worktree on its own branch and a process that holds `harness drive` on the task
  there. The hooks of the front checkout tell each result once. *Done* needs a closed task whose Definition of Done passes
  again on the final tree. A lane whose process is gone is interrupted and can go on from its handoff.
- **Limit of lanes.** By the time mode of the task, one fewer under elevated machine pressure, none started under critical.
  `[lanes] limit` of the project lowers it, and the human changes it while lanes run (`harness lane limit`).
- **Limits that exist.** At most two gates of one repository run at once by default. `harness resource run` queues heavy
  commands by pressure and priority.
- **Recall.** `harness task focus` prints the messages of the task (`recall_lines`): those that hold for the whole
  task first (a `decision` or `feedback` triaged with `--scope task` or `--scope project`), then the other decisions,
  then the newest ten of the rest, each part oldest first. The session brief names what holds in one line
  (`holds_line`). The handoff does not list them.

### Target

Dispatch and recall are built as described here.

**Dispatch.** For each independent task the front desk prepares a lane and starts the existing loop in it:

| Step | What happens | Borrowed from |
|---|---|---|
| 1. Place | A worktree on its own branch, registered as a lease of the task | Orca when it is there, else `git worktree` |
| 2. Work | The agent tool runs on that task in that place, in the background | `harness drive` |
| 3. Limit | A lane starts only below the limit of the time mode and of the machine; others queue with the reason | [A9](A9-time-sense.md), #103 |
| 4. Return | Done, blocked or a question goes to the front desk's next prompt | The task record and its asks |

The front desk reports the state in the task record. A worker's sentence that it is done changes nothing: only closing with
all checks passed does. A lane whose process is gone while its task is active is shown as interrupted,
with its handoff, and can be started again from there.

**Recall.** Taking up a task prints the messages linked to it, oldest first, decisions and constraints before the rest.
A constraint ("never call the supplier twice") is a decision that stays valid until the human takes it back.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| One worktree per lane | Several tasks in one checkout | Every check judges a tree. Two tasks in one tree judge each other's half-done work |
| Start the agent tool's own command | A worker built into harness | Harness has no model driver and will not get one |
| Results come from the task record | Collect the workers' final messages | A message is a claim. The benchmark has 20 corrections right after a claim of success |
| Keep a worktree with uncommitted work | Clean up at the end | Lost work costs more than disk. [H3](H3-reclaimed-environments.md) has the rules |
| Reuse the kind `decision`, marked as lasting | An eighth kind | More kinds mean more wrong choices |

### Failure modes

- **Two lanes change the same file.** They do not notice each other. The front desk names files changed in more than one lane
  before anything is merged.
- **Every lane waits for the human.** The questions are shown as one list, and the lanes show as blocked.
- **The front-desk session ends.** Lanes go on. The next session reads their state from the records.
- **Workers use up the machine.** The place slots and resource queue hold them; a held lane says for what it waits.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Message log and triage | [inbox.rs](../../rust/src/inbox.rs) | `add`, `triage_scoped`, `untriaged`, `for_task_in` |
| Recall when a task is taken up | [inbox.rs](../../rust/src/inbox.rs), [work.rs](../../rust/src/commands/work.rs), [brief.rs](../../rust/src/brief.rs) | `lasting`, `recall`, `recall_lines`, `cmd_task_focus`, `holds_line` |
| One task per checkout | [tasks.rs](../../rust/src/tasks.rs) | `focus_in`, `focused_in`, `in_checkout` |
| Which session owns a task | [hooks.rs](../../rust/src/hooks.rs) | `session_task`, `task_owned_by_session`, `background_waits` |
| Lanes | [lanes.rs](../../rust/src/lanes.rs) | `start`, `run`, `turn`, `set_limit`, `standing`, `news` |
| Workers | [route.rs](../../rust/src/route.rs) | `delegate`, `drive`, `work_order` |
| Gate slots per repository | [place_slots.rs](../../rust/src/place_slots.rs) | `admit`, `slot_limit`, `DEFAULT_SLOTS` |
| Machine pressure queue | [resource.rs](../../rust/src/commands/resource.rs) | `heavy_limit`, `observe_pressure` |

### What is left

1. A lane with a live agent and with a real Orca. Done when both are recorded with their versions.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| False done | Lanes reported done whose checks did not pass on their final tree, over lanes reported done | 0 |
| Instructions kept | Constraints still followed at the end, over constraints the human gave | 95% or more |
| Front desk free | p95 of the time from a message to the first answer while lanes run | 60 s or less |
| Gain | Wall clock of a set of independent tasks in series, over the same set in lanes | 1.5 or more with two lanes |

### Cases

| Case | Expected |
|---|---|
| Two independent tasks, both succeed | Two worktrees, two closed tasks, one summary with evidence ids |
| A worker says "done", its gate is red | Reported as not done, with the open item |
| Three tasks, limit two | The third is queued and says why |
| A worker is killed with uncommitted changes | Interrupted. The worktree is kept and can be continued |
| The human returns to a task after a day | Its messages come first, the constraint on top. Holds: a constraint given 50 messages before is the first line |
| Negative: "how far is the export?" | Answered from the record. No new lane, no new task |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the tests of `inbox` (25), `place_slots` (4), `route::tests` (38) and
`a_task_focused_in_one_worktree_is_not_in_hand_in_a_sibling` passed. Two worktrees with two active tasks were seen with the
built binary. An earlier result shows that parallel checking pays off: on 2026-12-21 two worktrees ran the full gate at the same
time in 10.66–11.63 minutes, where the second one in a series waited about 10 minutes first, three runs each
([RSI-006](../../experiments/rsi-006/measurement.md)).

On 2026-12-28, `test_taking_a_task_up_again_shows_what_the_human_said_holds_first`: a decision triaged with
`--scope task`, then 50 changes; after another task was taken up and this one taken up again, `harness task focus`
printed the decision first, then the newest ten changes and a count of the forty older ones, and the session brief
named the decision.

The dispatch cases above, except the last two, are tests ([lanes.rs](../../rust/tests/lanes.rs)): the real binary, real
worktrees and processes, and a script in place of the agent.

### What this cannot show

No live agent has run a lane, and Orca was a stand-in that takes its documented commands. The earlier result measures gates, not agents:
model quotas and merge conflicts may eat the gain.

## Open questions

- Should harness check the gate after each merge itself? Today the playbook asks the front desk to merge one lane at a time
  and run the gate after each.
- Should a stop from the human end every lane without the front desk? Today the playbook asks for `harness lane stop --all`.
