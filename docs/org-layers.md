# Organization harness — layering

[简体中文](org-layers.zh-CN.md)

**非通用 harness** is not a flat bag of skills. Meta harness **manages and creates** it through
**MECE layers** — same discipline as [skill kinds](skills-and-levels.md), plus **where in the org
pack tree** and **who may change which layer**.

## Three axes (orthogonal)

| Axis | Question | Values |
|------|----------|--------|
| **Kind** | What fails if this is wrong? | craft · stack · domain · site |
| **Domain scope** (domain only) | Industry vs org-product shape? | `shared` · `custom` (+ `extends`) |
| **Layer** (work / ownership) | What is the lowest level that can **own** the fix? | `task` … `company` (P5–P10) |

Kind and scope live in **pack paths** and `manifest.toml`. **Layer** lives on **tasks**, brief,
EKB front matter, and **gates who may change** org-wide artifacts.

## Layer ladder (org seating)

Formal top is **`company` (P10)** — the direction in technology, over years. **`platform` (P9)** holds the
portfolio: new domain ids, promoting `custom`→`shared`, org-wide gates. Map labels to your `project.toml` `[org.ladder]` (0.5); default names:

| Layer | Code (example) | Owns fixes at… | Typical org artifact |
|-------|----------------|----------------|----------------------|
| task | P5 (`1-2`) | One task / one change | Task DoD, handoff |
| module | P6 (`2-1`) | One module / package | Site `AGENTS.md` cites |
| system | P7 (`2-2`) | One service or bounded system | Domain **custom** binding; `harness playbook leadership` |
| cross_org | P8 (`3-1`) | Multiple teams / systems | Domain **shared** in org pack; cross-owner alignment |
| platform | P9 (`3-2`) | Org portfolio, new domains | Manifest id, promote, `[packs].rev` policy |
| company | P10 (`4-1`) | The company's or industry's direction in technology | None of its own; owes what P9 owes |

**升维:** `task.layer` = lowest layer that can hold the fix. Root cause higher → **escalate**;
no down-level patch that closes the ticket while leaving platform debt.

**Landed (0.2, P7 foundation):** a task records its layer (`harness task new|edit --layer <name|P5–P10|1-2–4-1>`,
normalized to `task|module|system|cross_org|platform|company`); an empty layer is left out of the record, so
existing tasks read as before. The layer is shown in `harness task show`, the session brief and the
handoff's managed block. Projects can enforce a high quality bar on senior layers by setting
`[gates] interrogate_layers = ["system", "cross_org", "platform"]` (or `["2-2", "3-1", "3-2"]`; naming P9 covers P10) in
`.harness/project.toml`, which requires an evidence-backed `harness interrogate` report before
stopping ([Operating Principles & Leadership](principles.md)).

**Landed (evidence quote, #433):** an attestation that cites a passing run is asked for `--quote` — the words in its
command or output that show the item — from `module` (P6) up, and of a task that names no layer. Naming no layer is not
a choice of the rung that asks for the least, so the most common way to create a task no longer asks for the least
evidence; only a task that says `task` (P5) is not asked. Tasks recorded before layers existed carry no `layer` and are
asked like the rest. The other readers of the layer — the brief, the archive, the basics asked by layer — still read an
empty layer as `task`.

**Landed (escalation gate):** `harness task escalate --layer <above> --why "<the root cause>"` records
that the root cause lives above the task's layer. The task then gains an `escalation` Definition-of-Done
item: it fails — and the stop gate refuses to close the task — until the task is raised to that layer
(`harness task edit --layer <that layer>`) or an ask carrying the escalation is sent to that layer's
owner (`harness ask send`). A task with no escalation record is asked nothing; `[dod] disable =
["escalation"]` switches the item off.

**Landed (owner map, M4):** a project declares its teams' directories under `[[owners.area]]`
(`owner`, `path` globs) in `.harness/project.toml`. A change that touches two owners or more adds an
`owners` item to the task's Definition of Done: the handoff carries an `## Owner map` section naming
each owner touched, or the task cannot close. A project with no areas is asked nothing;
`[dod] disable = ["owners"]` switches it off ([configuration](configuration.md#projecttoml)).

## Engineers on one machine (P7 collaboration)

One machine hosts several engineers (`harness engineer add <name>`); each is a home of their own.
The collaboration surface landed for the P7 layer, all file-based: every read across homes is
read-only, and the one write across homes is an explicit transfer that moves the record.

| Mechanism | Command | What crosses |
|---|---|---|
| Team board | `harness board --team` | Every engineer on this machine and their open tasks, read-only; another home is never written |
| Transfer | `harness task transfer <id> --to <engineer>` | One open task's record (task, handoff, asks) moves to the receiving engineer's home; the owner changes and the move is on the history |
| Export / import (other machines) | `harness task export <id> --out <file>`, `harness task import <file> [--to <engineer>] [--root PATH]` | A portable bundle (schema `harness.task.bundle/v1`): task record, handoff, asks and the evidence records the task references (each file SHA-256 bound; raw logs only with `--with-logs`, its digest and size always); the export lists what it carries and refuses on common sensitive content; the receiving side re-points `root` at its local checkout and refuses to overwrite an existing task id or evidence with different content |
| Peer ask | `harness ask send <id> --channel engineer --to <engineer>` | A draft ask is delivered to the other engineer's mailbox (`<home>/inbox/peer.jsonl`); the recipient sees it in `harness brief` and answers with `harness ask reply <id> "<what was done>"`, which writes the reply back to the asker's mailbox |
| Evidence by id | `harness evidence show <E-id>` | An evidence id is SHA-bound; the show reads a peer's record on the same machine when this engineer has none, says whose it is, and writes nothing |
| Layer scoreboard | `harness economics score --layer <P5–P10>` | Every task at one ownership layer across the engineers here, read-only, with the four reward indicators held for the layer as a whole ([economics](economics.md#landed-evaluation)) |
| Worker record | `harness worker show --worker <engineer>` | The peer's worker record (owner, org, executions, deliverables, budget balance read from their round ledger), read-only — refused (exit 4) when the two worker records name different organizations ([worker record](worker-record.md)) |

What is deliberately **not** crossed: another engineer's authority (`policy.toml`, `auth.json`,
`engineer.toml`), their tasks other than through a transfer, and their memory — the same rule as
[authorization](authorization.md#what-an-agent-cannot-do).

**Organizations on one machine (ORG-02).** A worker record (`harness.worker/v1`, `worker.json` in
the engineer home) names the organization a seat belongs to. When two homes both name one and the
names differ, the team board lists the other organization's engineer by name and org with
`another organization — not shown` and reads none of their tasks; `harness worker show --worker`
and `harness worker check --worker`, `harness evidence show <id>` and `harness task transfer` to
that engineer are refused with exit 4 (`cross-organization access refused`), and so are a peer
ask sent to them (`harness ask send --channel engineer`) and a reply to their peer mail
(`harness ask reply`); their peer mail is not listed or shown by `harness brief`, which counts
what it withheld. A home without a
worker record has no organization and is read as before. Switching the agent tool that executes a
worker (`harness worker use <tool> --version <v>`) appends a versioned execution and never touches
`engineer.toml` or `policy.toml`, so a permission cannot widen with the tool.

Meta harness enforces this weakly in brief (0.5+) and strongly in **keep / promote** gates
(P9 + human for portfolio moves).

## Org pack tree (physical layers)

One org remote; **directories are layers**, not separate repos:

```text
<org-pack>/
  manifest.toml                 # index: id, kind, scope, path, extends
  craft/                          # org craft extensions (kind=craft)
  stacks/<stack-id>/              # kind=stack
  domains/
    shared/<domain-id>/           # kind=domain, scope=shared  — org-wide industry rules
    custom/<line-id>/             # kind=domain, scope=custom, extends=[…]
      bindings/                   # MECE: 5–9 files, product/partner shape
  ops/                            # optional: H1 catalogue snippets for org scope (0.5)
```

**MECE rules:**

- Every pack entry has exactly one **kind** and one **path**.
- **custom** must `extends` shared ids it tightens — never silently weaken shared.
- **bindings/** hold nouns (tables, partners, SKUs); shared/custom **packs** hold invariant **sentences**.
- **site** never duplicates pack bodies — only `.harness/` + cites.

## Project binding layer

Products **pin a slice** of the org corpus — not the whole monorepo in one id list:

```toml
# .harness/project.toml
[packs]
remote = "git@example.com:org/acme-packs.git"
rev = "2026.12.18"

[domains]
ids = ["payments", "acme-payments-checkout"]   # subset for this repo

[stacks]
ids = ["go"]

[org]
# ladder = "…"        # 0.5: display + gate profiles
```

Several product repos may share `rev` but bind **different domain id subsets**. Meta harness
`harness packs show` resolves one id in the pinned copy; the brief loads the union the checkout declares (each custom domain with the shared domains it `extends`).

## Meta harness × layers

| Meta action | Layer discipline |
|-------------|------------------|
| **Create** (`harness packs new`) | Scaffold declares **kind**, **scope**, **path**; the author fills at that layer only, then `harness packs check` |
| **Manage** (`harness packs sync`) | Checkout the pinned rev whole, read-only; brief filters by project ids |
| **Keep** (`evolve keep`) | `--kind` / `--domain` routes to **craft** / **stack** / **domain** path; site → `.harness` |
| **Promote** | `custom`→`shared` inside org pack → **P9** + evidence; optional upstream to harness 仓 (通用 craft only) |
| **Rev** | Bump org tag → projects update `rev` → sync — **platform**-visible roll-out |

## Governance (who touches which layer)

| Change | Typical owner layer |
|--------|---------------------|
| Site tool / verify recipe | module (project PR) |
| New custom binding file | system (domain owner) |
| New shared domain rule in org | cross_org |
| New `[[pack]]` id, org-wide rev policy | platform |
| Universal playbook | harness maintainers (outside org object) |

## Checklist (org bootstrap)

1. Manifest lists **5–9** top-level domain ids (MECE); split shared vs custom.
2. Each product `project.toml` binds **≤9** domain ids it needs.
3. Tasks carry `layer` when escalated; EKB publish copies layer + kinds.
4. `evolve keep` refuses portfolio edits without P9-shaped owner ask (0.5).

## Related

- [Meta harness](meta-harness.md) — manage & create org harness
- [Skills and levels](skills-and-levels.md) — kind litmus
- [Data organization](data-organization.md) — two homes (harness 仓 + org pack)