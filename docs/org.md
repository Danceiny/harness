# Org — engineering staff as a system

[简体中文](org.zh-CN.md)

[From an engineering team to a company](company-loop.md) describes the company loop: build it, find customers, sell it, and
improve it — spending tokens to save human attention. This page is the organization model beneath
that loop. Leaders keep the decisions; execution seats run on tokens. Responsibilities, authority,
evidence, and unfinished work live in files and gates rather than in one person's head.

Engineering is the first Builder seat that already runs. The CLI, home directory and repository use
the name `harness`.

## What already exists

The kernel already models one seat. [Concepts](concepts.md) defines an engineer as a directory.
[Architecture](architecture.md) splits who is working from what is being worked on.
[Methodology](methodology.md) ships craft as playbooks and turns checkable rules into mechanisms.
[Meta harness](meta-harness.md) treats each company's non-universal institution as an org pack.
[Org layers](org-layers.md) say who may change which layer. [Enterprise stack](enterprise-stack.md)
federates the company's own tools.

What this page adds is the **org object** those pages imply: leaders, seats, institution, sites and
work, with a founder-sized start and a later widening from engineering seats to other knowledge-work
roles.

## Objects (MECE)

| Object | What it is | Where it lives today | Who writes it |
|---|---|---|---|
| **Leader** | A human who decides what matters and what may not be undone | The person at the desk; approvals on a registered channel | The human |
| **Seat** | A named worker with identity, memory, authority and evidence; its worker record (`harness.worker/v1`) names its organization and owner and keeps the execution history across agent-tool switches ([worker record](worker-record.md)) | Engineer home (`HARNESS_HOME`) | The seat, under gates |
| **Institution** | Reusable method and company rules | Universal craft in this repo's `data/`; company rules in one org pack git | Maintainers / org owners |
| **Site** | One repository's contract: verify, DoD, operations | `.harness/project.toml` | The site |
| **Work** | One task with a Definition of Done | Task record + `HANDOFF.md` | The seat in hand |
| **Runtime** | The model body that calls tools | Claude Code, Codex, dsh, … | Borrowed |
| **Workbench** | Parallel seats, worktrees, intake | Orca and similar | Borrowed / coexist |
| **Bridge** | Company IM, CI, knowledge base, org CLI | `[notify]`, `[archive]`, `harness x` | Declared, not embedded |

One machine may host several seats (`harness engineer add`, `harness engineer list`). One home is
one seat. Two homes share nothing unless copied. That is the staffing primitive: a seat is hired by
creating a home, not by prompting a model.

```text
  Leader(s)
      │  decisions, irreversible yes/no
      ▼
  Org  =  seats  +  institution  +  sites  +  bridges
      │
      ├── Seat (engineer home) ── runtime (dsh / Claude / Codex)
      ├── Workbench (Orca) fans seats across worktrees
      ├── Institution: playbooks + org pack @ rev
      └── Site: .harness/  +  harness x  +  verify
```

## Leader and token

The split is the product — governed by **Context, not Control** ([Operating Principles & Leadership](principles.md)).

**Leaders keep** work that needs human judgment and leadership:

- **clear goals and strategy:** what to build, what not to build (non-goals), what is urgent, and the bar that matters;
- **context and autonomy boundaries:** give seats full business context and trade-off rules (`harness template context-brief`) rather than step-by-step micromanagement;
- **irreversible acts:** money, external messages, data loss, exposure, publish, access, shared-change, owner-decision (`harness auth policy`);
- **taste, global trade-offs, and institutional health:** resolve cross-team conflicts, raise the bar, and prune dead gates (`harness retro --hygiene`).

**Seats on tokens keep** work that can be specified, checked and handed off:

- carry a task to `harness done` with full ownership inside reversible boundaries;
- prove with `harness prove` / `harness verify` and challenge high-bar work with `harness interrogate`;
- load a playbook when the work calls for it (`harness playbook`, including `leadership` for P7–P10 / `2-2`–`4-1` seats);
- ask peer owners early (`harness ask add`, `harness ask send --channel engineer`) and escalate blockers candidly with `--recommend`;
- leave a portable handoff (`harness handoff --check`).

A claim of done cites evidence. A stop with open items is refused. The leader is not a nudge loop.

The [hotel-benefits case](case-hotel-benefits.md) is the cost model: the first version of the code
existed on day one; the remaining days were verification, environments, waiting and false done.
That is staff cost. Org exists to put that cost on a system.

Calendar time the seat cannot compress — a supplier account, a review queue, a broken cluster —
stays calendar time. The seat records the ask and keeps working what it can.

## Founder start (minimum org)

An org of one leader and one seat is a complete org. Nothing below requires a platform team.

| Step | Command | Done when |
|---|---|---|
| 1. Seat | `harness setup` | `harness whoami` names the seat |
| 2. Body | `harness integrate` | `harness doctor` reports the runtime at an honest level |
| 3. Site | `harness init` | `.harness/project.toml` has a verify command |
| 4. Work | `harness task new` | The task has its own acceptance |
| 5. Run | the integrated agent, or `harness drive` | `harness dod check` is the finish line |
| 6. Close | `harness done` | Evidence ids exist; handoff is portable |

A second seat is `harness engineer add` plus its own `HARNESS_HOME`. A second site is another
`harness init`. Parallel seats on one feature use a workbench; this kernel does not grow an IDE
([landscape](integrations-landscape.md)).

Company institution comes after the first site can finish work:

1. Scaffold with `harness template pack-repo` (and the domain / stack templates).
2. Keep company bodies in the org pack git, never in this kernel repo ([data organization](data-organization.md)).
3. Pin `rev` and the site's domain ids in `project.toml`.
4. On close, optionally publish the cold record (`harness archive publish`).
5. Repeated lessons become checks (`harness lesson promote`) or kept artifacts (`harness evolve keep`).

`harness packs sync` materializes the pinned rev into the engineer home read-only; offline or
unreachable, the cached copy is used and said so, and a failed sync never stops a task. The pin in
`project.toml` is the contract, and `harness doctor` reports whether it is resolved.

## State

All state is files. An org that cannot be read with `cat` and moved with `git` / `rsync` is not this
product.

| Partition | Hot or cold | Truth |
|---|---|---|
| Seat home | Hot | Identity, policy, grants, memory, lessons, evidence, inbox, journal, leases |
| Site `.harness/` | Hot | Verify, DoD, tools, pack pin |
| Task + handoff | Hot, travels with git | What is being worked on |
| Universal craft | Shipped | `rust/data/` compiled into the binary |
| Org pack | Warm | Company craft / stack / domain at a pinned rev |
| Archive | Cold | Closed-task narrative in the company knowledge base |

Recall from a memory bridge is advisory. A LoopX todo does not skip `harness dod check`. An RSI
candidate does not become a check without the keep path or an owner-decision.

## Control loop

```text
leader speaks
  → inbox logs the message
  → seat triages (task / change / question / decision / feedback / stop)
  → work gets a Definition of Done
  → runtime acts; hook or harness drive holds the gates
  → undoable: silent; irreversible: leader
  → stop: dod check; open items refuse the stop
  → done: evidence, handoff, optional archive
  → same failure twice: lesson → check, or evolve keep
```

`harness brief` is the seat's start of turn. `harness board` is the org's open work. The clock
(`harness clock`) changes depth and waiting, not the Definition of Done.

One completion authority per machine. A workbench status hook may say the pane is idle; only this
kernel says the work is done.

## Roles beyond engineering

`engineer.toml` already carries `role`. The kernel does not care that the first seats are engineers.
The seat contract is role-agnostic: identity, inbox, work, DoD, auth, evidence, clock, handoff,
memory, leases.

What is engineering-specific today is the **craft**: the playbooks, the default verify detection,
the tripwires aimed at git and deploy. Widening to other knowledge work is a new craft pack and a
site contract for that role, not a new kernel.

| Role (later) | Same kernel | New institution |
|---|---|---|
| Engineer | seat, DoD, auth, evidence | current playbooks, repo verify |
| Other knowledge work | seat, DoD, auth, evidence | that role's craft + that site's checks |

Do not add a second kernel for a second role. Add a seat with a different `role`, and load that
role's institution. A role ships only when one real site can state Done as checks.

Until then the product speaks to founders about engineering staff, because that is the institution
already mechanised.

## Collaboration planes

From [integrations landscape](integrations-landscape.md):

- Runtime owns tool calls. Org wires hooks or drives from outside.
- Workbench owns panes and worktrees. Org records the work and the finish line.
- Long-run control and memory stay bridges.
- Peer products that also claim Done are contrast, never a second stop gate.

dsh is a runtime: skills roots, `AGENTS.md`, plugin gates, headless runs. Integration level stays
whatever was actually run ([integrations](integrations.md)). Orca is a workbench: coexist, merge
hooks, do not replace its status hooks.

## Invariants

1. A seat is a home, not a session.
2. Done is a command result, not a sentence.
3. The leader answers irreversible asks; a seat cannot approve.
4. Institution that can be checked is a check; the rest stays a playbook loaded on demand.
5. Company bodies stay in the org pack; this repo stays universal.
6. Borrow runtime, workbench, memory and company CLIs; do not rebuild them.
7. Say the integration level that was verified.
8. No new entity without a proven need ([CONTRIBUTING](../CONTRIBUTING.md)).

## Gaps (honest)

These are the engineering gaps between today's kernel and a founder-run org. They are listed so
nobody counts a page as a mechanism.

| Gap | Today | Mechanism to add | Acceptance |
|---|---|---|---|
| Founder narrative | [From an engineering team to a company](company-loop.md) describes the company loop (Builder, Seller, independent verification, RSI), the attention principle, and the 0.2 engineering seat that ships today; CLI stays `harness` | Keep the six-step founder loop true on one seat and one site | A founder can start the six-step table without reading the kernel internals |
| Pack materialize | `harness packs sync` checks out the pinned rev into the seat home, read-only; offline uses the cached copy | Keep the cached copy fresh and the manifest valid on every sync | `doctor` fails when the pin cannot be resolved or the manifest is invalid |
| Pack create | `harness packs new <name>` writes kind, scope and path from the shipped templates and runs the check | Add more templates as new kinds appear | A new pack has a valid manifest |
| Org operations catalogue | Sample federated three hotel-be make targets; each `harness x` waited for approval and did not deploy. hotel-be `project.toml` itself is still unfederated | Keep federation on the site contract | Three real operations run through `harness x` and leave evidence |
| Multi-seat front desk | Inbox and one task in hand | Parallel lanes that dispatch without a second completion authority | Two seats, two worktrees, one leader conversation |
| Role packs | `role` is identity text | Craft + site checks for a second knowledge role | One non-engineering site closes work on checks |
| Runtime coverage | Claude enforced; dsh remains `contract`: on 2026-12-26 both gates fired in dsh `0.3.0-rc.5` with a scripted model and hooks mounted by hand | Let `harness integrate` wire the bridge; keep the level honest | A dsh session with a real model hits auth and stop gates |

None of these gaps is a reason to add a daemon, a database, or an org UI. Companions stay over the
command line.

## Build order

1. Keep the founder loop true on one seat and one site (already the product).
2. Write this object model into the docs the founder and the implementer share (this page).
3. Make pack pin observable (`doctor`), then materialize the pin.
4. Federate company operations; archive closed work.
5. Parallel seats through a workbench, still one completion authority.
6. Rename the product when the org object is the thing people install.
7. Widen roles only after a second role has a checkable Done.

Each step lands with a command or a file the next seat can read. Advice that cannot be checked
stays in a playbook.

## Related

- [Operating Principles & Leadership](principles.md) — six operating principles, five leadership principles, Context not Control
- [Concepts](concepts.md) — seat, work, DoD, evidence, clock, handoff
- [Architecture](architecture.md) — files, two state roots, fail open
- [Meta harness](meta-harness.md) — manage and create a company's institution
- [Org layers](org-layers.md) — kind, scope, P5–P10
- [Enterprise stack](enterprise-stack.md) — bridges to the company's own tools
- [Design brief](design-brief.md) — the leader stays at the front desk
- [Economics](economics.md) — session tax, maintenance tax, attention, coordination
