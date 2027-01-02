# Task lineage — dynamic granularity, fork, writeback

[简体中文](task-lineage.zh-CN.md)

A **task** is the board's unit of commitment (title, goal, DoD, deadline). Real work does not stay at
one granularity: one chat spawns spikes, sub-agents, parallel hypotheses, and side threads. Harness
models that without forcing either "one giant task" or "unrelated new tasks".

## Route by responsibility

Use `harness inbox route M-4 --input - --dry-run --json` to preview the agent's proposed intent batch.
Writing is opt-in. Set `task_lifecycle = true` under `[project]` in `.harness/project.toml`
after upgrading every writer. Omit --dry-run to record it. Remove the setting to stop new routing
and reopening. Recovery, reading and settling existing obligations remain available. See `harness playbook task-lifecycle` for the JSON format. A version query
is a step. A discrepancy investigation creates one queued task. A progress question for an existing
incident adds an obligation to that task. No command execution is implied by a route.

Inspect `harness task obligations <id> --json`. Satisfy an investigation with a conclusion and
reproducible evidence. Use `harness task reopen <id> --cycle 1 --from M-7 --why "same batch still differs"`
for new human evidence contradicting the first closure. The same ID returns to the queue, with the
previous verdict in closures. A different incident has a separate outcome.
Use the same routing-capable version for all writers sharing an engineer home. Test in preview mode
before enabling writes. Older clients cannot enforce these records.

## Two layers

| Layer | Role | Closes when |
|-------|------|-------------|
| **Parent** | Narrative anchor, product DoD, human-visible commitment | Parent's own `harness done` |
| **Fork** | Derived session/thread — spike, investigation, delegate run | Fork's narrower DoD; **writeback** to parent |

Parents stay **open** while forks run. Closing a fork does **not** close the parent — and the parent cannot
close while any fork is unsettled: its `forks` DoD item fails and names each open fork.

## Fork

```sh
# Parent is the task in hand (or `--task <parent-id>`)
harness task fork "Spike circuit breaker library" \
  --goal "pick one approach without blocking the main line" \
  --dod "Conclusion in handoff with evidence id"
```

- Same repository as the parent; created in a sibling worktree, the fork binds to that checkout (`root`, `branch`,
  `checkout`, baselines) and its changes are measured from where it began there. `base` is pinned at fork time.
- **Lighter DoD** — only what this thread must prove.
- Default: **focus moves to the fork**; parent becomes `paused`. Use `--no-focus` to queue the fork.
- Registered on the parent as `forks[]`; child has `parent`.
- **Dependencies:** `--after <fork-id>` (repeatable) or `harness task needs <fork> -t <earlier-fork>` orders a fork
  after sibling forks. A link that would close a circle is refused and the circle is named. A fork whose
  dependencies are not done yet does not take focus, is not offered by the queue or the board's next pick, and the
  board shows what it waits for (`waiting for: …`).
- **Settling:** a fork is settled by `done`, or by `cancelled` with a written reason (`harness task cancel <fork> --why
  "<reason>"`); the reason is written into the parent's handoff. Cancelled without a reason does not settle it.
- **Carrying it:** `harness task export <parent> --with-forks` carries the open forks with their handoffs, asks and
  evidence; `harness task import` places them in the receiving home, re-pointed at the local checkout.

### Fork ids (recall)

```text
{parent-id}-F-{slug}[-{n}]
```

The `-F-` segment is deliberate: `rg 'T-payments-20260301-.*-F-'` under `tasks/` lists every
thread hung off that day's parent. See [task ids](task-ids.md) for top-level id shape.

Implementation: [`tasks::fork`](../rust/src/tasks.rs), [`tasks::task_id_fork`](../rust/src/tasks.rs).

## Writeback

When a fork reaches a conclusion, facts must flow **up** to the parent — otherwise the parent handoff
rots while side conversations hold the truth.

On **`harness done`** for a fork (all fork DoD items pass), harness:

1. Appends a dated line to the **parent** `HANDOFF.md` log (`writeback from fork …`).
2. Pulls a short excerpt from the fork's **Current state** section when present.
3. Sets `writeback_at` on the fork (idempotent).

Manual retry:

```sh
harness task writeback --task <fork-id>
```

Human rule of thumb: after writeback, **refocus the parent** and fold the fork's decision into
**Decisions** / **Next steps** on the parent handoff — writeback is the audit trail, not a substitute
for integration.

## Unbounded depth

Forks may fork again (`parent` chain). Board priority and DoD stay **per record**; recall uses:

- `index.json` `parent` field
- `rg -F '-F-'` or parent slug prefix
- `harness task show` → Parent / Forks

## Post-close inquiry (your “later someone asked” loop)

The parent task is **`done`** — the commitment shipped — but questions keep arriving. Each question
is a short **inquiry** thread, not reopening the parent.

```sh
harness task focus T-payments-20260301-add-retry   # or --task on inquire
harness task inquire "当时为什么没选 HedgingStrategy B？" \
  --goal "新同事在复盘邮件里问的"
```

| Piece | Behavior |
|-------|----------|
| **Id** | `{parent-id}-Q-{slug}` — `rg '…-Q-'` lists every later question |
| **Context prefix** | New inquiry's handoff **Current state** includes the parent's **`## Inquiry archive`** (all prior Q&A) |
| **Answer** | You work in the inquiry thread (read code, logs, evidence); `harness done` when the answer is written |
| **Writeback** | Appends **Q + A** to the parent's inquiry archive and the log — the archive is the **prefix for the next ask** |

The parent record stays `done`; the archive grows without bound. Forks (`-F-`) are for work **while**
the parent is open; inquiries (`-Q-`) are for **after**.

### When the question spans several tasks

Real stories cross tasks (payments retry **and** gateway rollout). Two mechanisms:

1. **`related`** — durable links on the task record:

   ```sh
   harness task relate T-gateway-… T-payments-…
   ```

   Every later `inquire` on the gateway task loads **both** conclusions and both inquiry archives
   (parent first, then `related` in order).

2. **`--context`** — one-off extra tasks for this question only:

   ```sh
   harness task inquire "端到端超时谁拍板的？" \
     --task T-gateway-… \
     --context T-payments-… --context T-oncall-…
   ```

The inquiry record stores the stitched set in `context_tasks` so you can see what was in scope.
Writeback still lands on the **inquire parent** (the task you `--task` / focus); other tasks stay
read-only context unless you inquire on them separately.

### Semantic suggestions (runtime bridge, not kernel graph)

**Undirected** “these tasks belong together” needs **semantic retrieval** — not `root`/date heuristics.
The kernel exposes commands; **indexing and search live in the runtime** ([task recall bridge](task-recall-bridge.md)).

| Mechanism | Role |
|-----------|------|
| `task relate` / `--context` | **Explicit** edges you stand behind |
| `task suggest-context "<question>"` | Asks the bridge for ranked local `T-…` ids |
| `inquire --suggest` | Merges bridge hits into this inquire's context (no silent `relate`) |
| `[task_recall] suggest` / `index` | One-line subprocess hook (OpenClaw-style ease) |

`provider = auto`: custom `suggest` command first, else OpenViking, else fail closed with a doc link.
Until a bridge is configured, use explicit `relate` and `--context` only.

Implementation: [`task_recall.rs`](../rust/src/task_recall.rs), [`tasks::inquire`](../rust/src/tasks.rs),
[`handoff::multi_inquiry_context`](../rust/src/handoff.rs).

## What this is not

| Pattern | Harness |
|---------|---------|
| New top-level task from inbox | `harness task new --from M-n` |
| Side work with no lineage | `harness done --task <id>` on a standalone task |
| Closing the whole effort | Parent `done` after forks are writeback-closed or explicitly waived |

## Related

- [Concepts — Task](concepts.md)
- [Task ids](task-ids.md)
- [Handoff](concepts.md#handoff)
## Evaluate an opt-in trial

Run `python3 scripts/task-lifecycle-replay.py labels.jsonl capture.jsonl` locally.
Use one object per message. Independently label each id with parts containing part_id,
route and target for existing tasks. Capture the JSON output of the route preview with
the same identifiers. Supply a Boolean released label for Stop cases. Add observed
released, manual_calls, duplicate_tasks and unauthorized_releases from the test driver
when measured. The tool reads those values and does not infer them from prompt text.
Exit 0 requires all measurements and no mismatches. Exit 1 means a failure, 2 invalid
input and 3 incomplete measurement. Keep captures local. Use
`python3 scripts/task-lifecycle-replay-test.py` to exercise the evaluator.
