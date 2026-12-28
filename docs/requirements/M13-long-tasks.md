# M13 · Long tasks

[简体中文](M13-long-tasks.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.5 |
| Tracked by | [#261](https://github.com/Danceiny/harness/issues/261) |
| Read against | `0491cb0`, 2026-12-24 |

**One long task can be carried across sessions and machines, and a large one can be split into parts that hold
together.** Forks give a part its own record and acceptance; they can wait for sibling forks (a circle is refused),
the parent cannot close while a fork is unsettled, a fork is bound to and checked in the checkout it is taken up
in, and an export of the parent can carry its unfinished forks.

## Requirement and scope

Work of several days is cut into parts. Each part has its own Definition of Done and knows which parts it waits for.
The whole is done when every part is done and the whole was checked again. Any session on any machine can
go on from the last checkpoint.

Out of scope: running parts at the same time ([A8](A8-front-desk.md)), and driving long unattended goals, which stays
with LoopX.

## Design

### How it works

- **Parts.** `harness task fork` creates a child with its own acceptance, deadline, handoff and checkout binding, and lists
  it on the parent. `--after <fork-id>` (or `harness task needs <fork> -t <part>`) orders a fork after sibling forks;
  a link that would close a circle is refused, and the cycle is named. A fork whose dependencies are unfinished is not
  offered by the queue or the board's next pick, and the board says what it waits for.
- **The parent waits.** While any fork is unsettled the parent's `forks` DoD item fails and names each open fork. A fork
  is settled by `done`, or by `cancelled` with a written reason (`harness task cancel <id> --why "<reason>"`); a
  cancellation without a reason does not settle it. The reason is written into the parent's handoff. A task without
  forks has no `forks` item and behaves as before.
- **A part has its own place.** Taken up in another checkout of the same repository (a linked worktree), a fork moves
  there (`root`, `branch`, `checkout`, baselines) and its change is measured from where it began there, checked in that
  checkout, not the parent's.
- **Carrying the whole.** `harness task export <parent> --with-forks` includes its open forks (each with its handoff,
  asks and evidence; closed forks stay behind). `harness task import` places the parent and the forks in the receiving
  home, re-pointed at the local checkout; the next ready part can be taken up there.
- **Continuing.** `harness checkpoint` writes the handoff line the next session reads. Forks can fork again. After the
  parent is done, `harness task inquire` answers later questions, and `harness task relate` links tasks of one story
  ([task lineage](../task-lineage.md)).
- **Unattended.** `harness drive` starts the agent tool again and again until the task is done, blocked or out of budget. A
  project bound to LoopX mirrors each new task as a todo, whose completion runs `harness dod check`.

### Target

**Dependencies.** A fork may name the parts it needs, by id. A part is ready when all of them are done:

```text
schema ──► writer ──► parent: whole gate on the merged tree
   └─────► reader ──┘
```

The queue and the board offer ready parts only and say what the others wait for. A part that would close a circle is
refused when the link is made.

**The parent waits.** While a fork is open, the parent has one open item that names it. A fork is settled by done, or
by cancelled with a reason. The parent's own acceptance still runs on the final tree: parts that pass one by
one prove nothing about their sum.

**A part has its own place.** Taken up in another checkout of the same repository, a fork moves there and is checked
there. Its base is the commit it started from.

**Carrying the whole.** An export of the parent can include its open parts, with the same digests per file as today.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Extend the fork | A new kind of record for subtasks | A fork has a parent, an acceptance, a handoff and a writeback. Only the order is missing |
| Dependencies are part of the task record | Leave the order to LoopX | The close of the parent is decided here, and most projects have no LoopX |
| The agent proposes the split | Harness splits the task | Cutting work needs judgement. Harness has no model of its own |
| Every open fork holds the parent | Only forks marked as required | An exploration nobody finished is a fact worth one cancel with a reason |

### Failure modes

- **Too many small parts.** Each has a handoff to keep. The review shows how many parts closed within minutes.
- **A part is cancelled but others need it.** They stay not ready, and the board names the cancelled part.
- **Two parts change the same lines.** Each passes alone. The conflict shows at the merge, and the parent's gate decides.
- **An old record without dependencies.** It loads as today, and the parent's new item lists its open forks at once.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Fork, writeback, close | [tasks.rs](../../rust/src/tasks.rs) | `fork`, `fork_after`, `spawn_lineage`, `writeback_to_parent`, `close`, `fork_gate`, `is_fork`, `fork_settled`, `forks_of` |
| Dependencies and readiness | [tasks.rs](../../rust/src/tasks.rs) | `add_dependency`, `drop_dependency`, `waiting_for`, `is_ready` |
| Checkout binding | [tasks.rs](../../rust/src/tasks.rs) | `bind_checkout`, `fork_checkout` |
| Checkpoints and handoff | [handoff.rs](../../rust/src/handoff.rs) | `checkpoint`, `section_excerpt` |
| Moving one task | [bundle.rs](../../rust/src/bundle.rs) | `export`, `import`, `NOT_CARRIED`, `ExportOptions`, `prepare_export_task`, `Imported` |
| Unattended loop | [route.rs](../../rust/src/route.rs) | `drive`, `continue_prompt` |
| LoopX bridge | [loopx.rs](../../rust/src/bridge/loopx.rs) | `push`, `validation_command`, `status_pull` |
| Next task at a stop | [hooks.rs](../../rust/src/hooks.rs) | `next_in_queue`, `session_task` |

### What was built

1. Hold the parent while a fork is open: the `forks` DoD item in `tasks::evaluate` (`tasks::fork_gate`), settled by
   `done` or `cancelled` with a reason.
2. Bind a fork to the checkout it is taken up in: `tasks::bind_checkout` on `focus_in` and `tasks::fork_checkout`
   on creation; change checks use the fork's baseline and root.
3. Dependencies, readiness and refusal of circles: `tasks::fork_after`, `tasks::add_dependency`, `tasks::waiting_for`,
   `tasks::is_ready`; the queue (`hooks::next_in_queue`), the `done` next-step hint, the board text and the board JSON
   `waiting_for` field show or skip unready forks.
4. Export a parent with its open parts: `bundle::ExportOptions::with_forks`, nested `Bundle` entries, recursive
   `prepare_export_task` / `check_bundle_at` / `render_bundle`, and `Imported::forks`.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Parents closed too early | Parents closed with an unsettled fork, over all closed parents with forks | 0 |
| Wrong offers | Offers of a part whose needs are not done, over all offers | 0 |
| Clean restarts | Interrupted parts where the next session names the right next step without asking, over all interrupted parts | 90% or more |
| Late integration defects | Defects first found by the parent's gate, over all defects of the task | Reported first, no target |

### Cases

| Case | Expected |
|---|---|
| Parent passes everything, one fork is queued | Not done, names the fork in the `forks` item |
| The fork is cancelled with a reason | The parent may close, and its handoff shows the reason |
| B needs A, B is P0, A is P1 | A is offered, B is shown as waiting for A |
| A needs B is added while B needs A | Refused, and the circle is named |
| A fork is taken up in a second worktree and a file changes there | The change is that fork's work, checked there |
| Both parts pass, their merge breaks a test | The parent stays open |
| Negative: a task without forks | Nothing changes |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `cargo test --lib` for `fork` (2 passed), `inquir` (3), `bundle` (15), `route::tests` (38) and
`loopx` (21, against a stand-in for LoopX). The three gaps were seen in a throwaway home with two worktrees of a scratch
repository. The LoopX bridge was run against the real tool earlier ([Integrations](../integrations.md)), not today.

### What this cannot show

No real task has been split this way, so nothing says that splitting saves time. The bad experience is on record: the
[benchmark case](../case-hotel-benefits.md) ran in one session through 54 compactions. A tidy tree of parts can still
be the wrong split.

## Open questions

- Should a fork without its own acceptance be refused when it is created, not only when it closes? Proposed: yes for a
  part others need.
- Does LoopX need the dependencies? Proposed: mirror them only when its published interface takes them.
