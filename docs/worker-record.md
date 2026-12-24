# Worker record — switch the agent tool, keep the work

[简体中文](worker-record.zh-CN.md)

A **worker** is a seat that keeps its work when the agent tool executing it changes. Claude Code,
Codex, another CLI or a cloud runner are interchangeable **executions**; the worker is the seat
that owns the task, the budget, the deliverables and the history. Switching the tool changes the
`executions` list, and nothing else.

The record is `worker.json` in the engineer home (`$HARNESS_HOME/engineers/<name>/worker.json`,
beside `engineer.toml`), schema `harness.worker/v1`. It is written by the kernel commands below;
nothing in it is authoritative for anything the kernel already keeps elsewhere.

## What the record holds — and what it points at

| Asset | Where the truth lives | What `worker.json` holds |
|---|---|---|
| Owner, organization | `worker.json` | `id`, `org`, `owner`, `engineer` — never changed by a tool switch |
| Budget balance | The round ledger (`rounds/<id>/`, `harness economics reconcile`) | `round` — the id only; `worker show` reads the balance from the ledger |
| Deliverables | `worker.json` + the files on disk | `deliverables`: path, SHA-256, size, evidence, **delivery key**, revisions |
| Open items | The task records (`tasks/<id>/task.json`, `asks.json`, `HANDOFF.md`) | nothing — `worker show` reads them from the same home |
| History and evidence | `worker.json` `executions` + the evidence store | per step: `seq`, `at`, `tool`, `version`, `model`, `task`, `session`, `evidence`, `authority`, `what` |
| Authority (permissions) | `engineer.toml`, `policy.toml` — the human's | a digest per execution (`authority`), checked by `worker check`; never edited by `worker` |

Why it points instead of copying: a second copy of a budget or a DoD is a second truth. The
authorization kernel never reads `worker.json`, so nothing written into the record — by a tool
switch or by an agent — can widen a permission. Each execution stores the digest of
`engineer.toml` + `policy.toml`; a tool switch records the same digest, and a later human edit is
reported by `harness worker check` until the next `harness worker use` re-baselines it.

## Minimal fields (`harness.worker/v1`)

Only six keys are required; the rest are optional and left out when empty.

| Field | Meaning |
|---|---|
| `schema` | `"harness.worker/v1"` |
| `id` | Worker id (default: the engineer id) |
| `org` | Organization the worker belongs to (`harness-rd`, `pinecone-desk`, …); an empty `org` is refused by `init`/`migrate` |
| `owner` | The engineer id accountable for the work (default: the engineer id) |
| `engineer` | The engineer home name on this machine (`engineers/<name>`) |
| `executions` | The versioned history (may be empty) |

Optional: `round` (the ledger round), `current` (the latest tool and version), `deliverables`,
`migrated_from` (the old Engineer data a migrated record came from). Unknown keys are kept.

An execution is `{seq, at, tool, version, model?, task?, session?, evidence?, authority, what?}`.
`version` is required to be a real version: a step recorded without `--version` stores `"unknown"`
and `harness worker check` reports it. A deliverable is `{id, at, path, root?, sha256, bytes,
task?, evidence?, delivery, note?, versions[]}`; each entry of `versions` is one revision
`{revision, at, sha256, bytes, evidence?, execution, note?}`.

## Commands

```sh
harness worker init --org harness-rd --round round-1   # write worker.json for this engineer home
harness worker use claude --version 2.1.353 --model deepseek-flash --evidence E-… --task T-…
harness worker deliver retry.py --delivery run-1:cand-1 --evidence E-… --task T-…
harness worker show                                     # owner, current tool, budget balance, executions, deliverables, open items, evidence
harness worker show --json
harness worker check                                    # exit 0 when sound; 2 with the problems otherwise
harness worker migrate --org harness-rd                 # old Engineer data → a v1 record (prints; --write writes)
```

- `worker use <tool> --version <v> [--model M] [--task T] [--evidence E] [--round R] [--note TEXT]`
  appends one execution (`seq` 1, 2, …), sets `current`, and compares the authority digest with
  the previous step. It never writes `engineer.toml` or `policy.toml`. The step's `session` is
  `HARNESS_SESSION` when it is set (the hooks and Claude Code's env file export it); when it is
  empty — an agent calling the command itself, a Codex shell — it is the session the agent's
  session-start hook noted for the agent process this command runs under (the process table,
  matched by pid and start time). When neither is there the step is recorded without a session
  and the command says so; it never takes the session that claimed the task, which after a tool
  switch is the previous tool's.
- `worker deliver <path> --delivery <key> [--evidence E] [--task T] [--root DIR] [--note TEXT]`
  content-addresses a file inside the workspace. A deliverable is `(delivery, path)`:
  - same content again — nothing is added ("not added twice");
  - changed content — a **new revision** of the same deliverable, same delivery key;
  - a second file under the same key — a second deliverable with the same key.
  One delivery key is one row in the round ledger and is charged once however many executions,
  files and revisions it took. When the worker names a `round`, the same command marks that key
  **effective** in the round (`rounds/<id>/effective.jsonl`, what `harness economics reconcile`
  counts), once: delivering again, or marking it again with `harness economics round --id <id>
  --effective <key>`, writes nothing. A named round that does not exist refuses the delivery
  before either is written, so a delivery is never booked in the record and not in the ledger. A
  worker without a round books the record only and says the ledger was not marked.
- `worker check` validates the schema, ids, the execution sequence and versions, the authority
  digest, the deliverables on disk (SHA-256), the evidence ids in this home's store, and the
  round's budget (`over_budget` is a problem). A missing round or a missing deliverable is a
  problem, never a guessed value.

## Three guarantees

**Cross-organization access is refused.** When two engineer homes on one machine both have a
worker record with an organization and the organizations differ, the current worker cannot read
the other's record, check it, show its evidence by id, list its tasks on the team board or
transfer a task to it. Each is refused with exit 4 and the message `cross-organization access
refused: this worker belongs to organization …`. The peer mailbox holds the same line:
`harness ask send <id> --channel engineer --to <name>` to another organization's worker is
refused (exit 4, nothing delivered, the ask stays a draft); a peer ask or reply that another
organization left in this mailbox anyway (an older binary, a hand edit; by the `org` the sender
stamps on each event, or by the sender's worker record) is not listed, not shown by
`harness brief` — which says only how many were withheld — and `harness ask reply` to it is
refused (exit 4, nothing written back). `harness board --team` lists the other
organization's engineer by name and org and prints `another organization — not shown`; none of
their tasks are read. A home **without** a worker record has no organization, so old Engineer data
keeps working exactly as before.

**Permissions do not widen with the tool.** The authorization kernel reads `policy.toml` and
`engineer.toml` only. `harness worker use` records a digest of those two files beside each
execution; the digest is the same before and after a switch, `harness auth policy` is
byte-identical, `harness auth check` returns the same verdict for the same command, and the
pre-tool hook refuses the same command under the new tool's name. `worker check` reports
`authority changed since execution N` when a human edits the rules — it never reverts them.

**The same delivery is not double-accounted.** Two parts:
- the worker record: one delivery key → one ledger row; revisions and extra files under the key
  add no second delivery; the same content delivered again is not added;
- the round ledger: `harness economics reserve` refuses a call id already held or settled,
  `harness economics settle` folds a repeated `event_id` (or a retry of the same `call_id`) into
  the one charge, and `harness economics reconcile` lists one row per delivery key;
- the two together: `harness worker deliver` marks its delivery key effective in the worker's
  round, and a key is marked once whichever of `worker deliver` and `economics round --effective`
  came first, so `effective_deliveries` counts it once.

## Old Engineer data and migration

Old Engineer data — an `engineer.toml` with identity and tiers only, tasks without `root`,
`baselines`, `layer` or `parent`, no `worker.json` — **reads as before**:

- `harness whoami`, `harness task list`, `harness task show`, `harness handoff` read it unchanged
  (the task record's newer fields are optional);
- `harness worker show` says there is no record and how to make one (exit 1); `harness worker
  check` says the same;
- no organization → no cross-organization refusal.

To derive a v1 record: `harness worker migrate --org <id>` reads `engineer.toml` (and `--from
<old home>` another home, read-only) and prints the record; `--write` writes `worker.json` in the
current home (never overwriting one without `--force`). The derived record sets `id` and `owner`
to the engineer id, `engineer` to the home directory name, `org`/`round` from the flags, and
`migrated_from` to `{engineer_toml, engineer_id, engineer_name, at}`. Nothing else is rewritten.
The sample is [`experiments/worker-01/migration/old-engineer/`](../experiments/worker-01/migration/README.md) (steps: [migration README](../experiments/worker-01/migration/README.md))
and the test `rust/tests/worker_record.rs` runs the migration against a scratch copy of it.

## Demonstration (ORG-02, issue #29)

[`experiments/worker-01/`](../experiments/worker-01/README.md) runs one R&D task (cap
`retry.backoff` at 8 s in a Python repo) and one non-R&D task (a helpdesk reply and FAQ draft for
ticket TK-1042 under the Org Pack rules of the ORG-01 `pinecone-desk` draft). For each task, step 1
runs in Claude Code headless and step 2 in Codex CLI headless, on the same task record, handoff,
evidence store, round ledger and worker record. The recorded run (`results/run.json`) shows the
owner, budget balance, deliverables, open items and evidence surviving the switch, the
cross-organization refusals, the unchanged policy and the one-row-per-delivery reconciliation.

## Related

- [Concepts](concepts.md#engineer) — engineer, task, handoff, evidence
- [Org](org.md) — seats, leaders, the org object
- [Org layers](org-layers.md) — P5–P9, the collaboration surface across engineer homes
- [Economics](economics.md#round-budgets-reserve-settle-reconcile-a3-accounting) — round budgets, reserve/settle, dedupe, reconciliation
- [Authorization](authorization.md) — what an agent cannot do
- [Meta harness](meta-harness.md) — org packs
