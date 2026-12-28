# Data organization

[简体中文](data-organization.zh-CN.md)

How **general harness** partitions data. Skill **kind** (craft / stack / domain / site) is a
second axis — [skills and levels](skills-and-levels.md).

**Core rule — partition 3 has exactly two homes (no third pack repo):**

| Home | What |
|------|------|
| **Danceiny/harness** | 跨组织通用：`rust/data/` → compiled with the binary (playbooks, contract, policy, skill, **templates**). **There is no sibling “universal packs” git** — do not split another remote for the same job. |
| **Org pack git** (one remote per org) | 组织非通用：craft / stack / domain bodies. **Not** in harness or product repos; harness **manages** pin, sync, manifest, create, evolve. |

“不进 harness 仓” = **组织 pack 正文 only**. 通用内容跟内核 **同一个仓** 发行。

DB / queues / partners are outside harness.

The universal core is the **meta harness**: it **manages** and **creates** each org’s **非通用
harness** (org pack + pins + evolution) without putting org bodies in Danceiny/harness —
[meta harness](meta-harness.md).

## Four partitions (MECE)

| # | Partition | Question | Harness role |
|---|-----------|----------|--------------|
| 1 | **Runtime** | Who is working; what is hot? | R/W engineer home |
| 2 | **Contract** | What must this checkout obey? | R/W `.harness/` (**site** only) |
| 3 | **General knowledge** | What reusable skill applies? | **Harness repo** (通用) + **one org pack remote** (组织) |
| 4 | **Archive egress** | What leaves on task close? | Optional EKB adapter |

```text
  Partition 3 — two homes only
  ┌─────────────────────────┐     ┌──────────────────────────┐
  │ Danceiny/harness (通用)  │     │ org pack git @ rev (组织) │
  │ embed + templates       │     │ harness packs sync → …    │
  └───────────┬─────────────┘     └────────────┬─────────────┘
              └──────── brief: harness data ────┴─ org ids ──► site
```

## 通用 — Danceiny/harness（与内核同仓，无兄弟 pack 仓）

```text
rust/data/
  policy.default.toml
  contract.md
  skill/SKILL.md
  playbooks/*.md
  templates/*.md          # task docs + pack-repo | pack-domain | pack-stack
```

Cross-org craft changes = PR to **Danceiny/harness**. No org names or product facts here.

**0.2:** `rust/src/data.rs` embeds this tree for a single install with no extra clone.

## 组织 — org pack git（可管理，不进 harness）

Org skill bodies live in a **dedicated remote**. Harness is the control plane:

| Concern | Mechanism |
|---------|-----------|
| **Pin** | `project.toml` `[packs] remote` + `rev` |
| **Materialize** | `~/.harness/packs/org/<project-id>/<rev>/` (checkout cache) |
| **Sync** | `harness packs sync` — fetch `[packs] remote` at `[packs] rev` into `~/.harness/packs/org/<project-id>/<rev>/`, read-only, no `.git`; offline or unreachable remote uses the cached copy and says so; a failed sync never blocks a task |
| **Index** | `manifest.toml` in the org remote |
| **Inspect** | `harness packs list` and `harness packs show <name>`; the manifest at the pack's root (`manifest.toml`) names every pack's id, kind, scope and path |
| **Create** | `harness packs new <name>` — a minimal pack from the shipped domain / stack templates, checked by `harness packs check`; the repo templates (`harness template pack-repo`) stay for a by-hand start |
| **Evolve** | `evolve keep --kind …` → **org pack** worktree (not harness repo) |
| **Health** | `harness packs check [<dir>]` and `harness doctor` — pinned copy synced, manifest valid, declared ids resolve |

### Org pack commands

| Command | What it does |
|---|---|
| `harness packs sync` | Fetch `[packs] remote` at `[packs] rev` into the engineer home (`packs/org/<project-id>/<rev>/`), drop `.git`, make the tree read-only. `--offline` uses the cached copy and says so; `--rev` / `--remote` fetch another revision once. A `tools.toml` at the pack root is the organization's operations ([H1](requirements/H1-operations-catalogue.md)): after a sync of the pin, what it adds to the contract is in force and what it drops waits for the human. |
| `harness packs list` | Every pack in the pinned copy (id, kind, scope, path, extends), marking the ids the project declares. |
| `harness packs show <name>` | One pack's body and bindings; with no name, the manifest. |
| `harness packs check <dir>` | Validate `manifest.toml` and every body: unique ids, kind, scope and path agree with the content, front matter agrees, bindings shape, no orphans, **no authority keys or files** (only `[org]`, `[[pack]]` and the five body keys are allowed). |
| `harness packs new <name>` | Create a minimal pack from the shipped templates (or add one to an existing org pack) and run the same check on the result. |

The brief loads only packs the project declares in `[domains].ids` and `[stacks].ids` (a custom
domain also brings the shared domains it `extends`), as optional `Org pack <id> [kind]: ...` lines
inside `[brief] max_chars`. An unsynced pin or an invalid manifest loads nothing and adds one
short note; an org pack can never widen authorization — it declares no rules, tools or grants, and
`harness doctor` fails a pinned copy that is missing or invalid.

Product repos declare ids only — never vendor pack trees into `docs/`:

```toml
# .harness/project.toml
[packs]
remote = "git@example.com:org/acme-packs.git"
rev = "2026.12.18"

[domains]
ids = ["acme-payments"]

[stacks]
ids = ["go"]
```

Org pack layout (layered — detail in [org layers](org-layers.md)):

```text
acme-packs/
  manifest.toml
  craft/
  stacks/go/
  domains/shared/<id>/
  domains/custom/<line>/bindings/
```

## 1. Runtime — engineer home

`HARNESS_HOME`: tasks (0.2), evidence, auth, memory, inbox, and **org pack checkouts** under
`packs/org/…`. One task is in hand per checkout: focus lives in `tasks/focus-<checkout>` (a short digest
of the checkout's git directory: the main checkout `.git` and each linked worktree `.git/worktrees/<name>`
are distinct), with the old single `tasks/focus` read only as a fallback for its own checkout. DoD state
is per checkout too: `projects/<project>/checkouts/<checkout>/` holds `dod-cache.json` (passed checks,
merged under a lock so concurrent sessions keep each other's receipts), `dod-last.json` and `gates.json`
(the detected verification command). The old shared files under `projects/<project>/` are read once as a
seed for the checkout of the task their `dod-last.json` names (or the main checkout) and are never
deleted or trusted by a sibling checkout. Accepted contracts are per checkout as well: `contracts/<place>.json`
holds one record per checkout under `checkouts/<checkout>`, written by locked merges, so accepting or
tightening a contract in one worktree never becomes another's; an old place-level record seeds only its
own checkout (its recorded root, or the main checkout when it cannot be attributed). Requests in `auth.json`
record the `checkout` they came from (omitted outside a project): the human's list stays project-wide, while
`harness dod check`'s approvals item and contract review look only at the calling checkout; the
standing-grant count and the grant stay per place (the repository and its worktrees). Tasks, evidence and
memory stay the engineer's and are shared across checkouts.

Tasks live **only** in the engineer home — there is no in-repository mirror and task records are never
committed. Moving one task to another machine or engineer is an explicit portable bundle (owner decision
of 2026-12-21, item 3): `harness task export <id> [--out FILE]` writes one JSON file (schema
`harness.task.bundle/v1`) with the task record, `HANDOFF.md`, `asks.json` and the evidence records the
task references (each file with a SHA-256 digest and byte count; raw `output.log` only with
`--with-logs`, its SHA-256 and size always); before writing it lists the files it will carry and refuses
on common sensitive content; `harness task import <bundle>
[--to <engineer>] [--root PATH]` validates it, writes the evidence into the receiving engineer's
`evidence/<project>/<day>/<id>/`, places the task in their `tasks/<id>/`, and re-points `root` (and each
baseline's `place` digest) at the local checkout. The bundle does **not** carry leases, auth grants, the
focus pointer, other tasks, memory, inbox, the journal, evidence artifacts, or the engineer's identity
and policy.

## 2. Contract — product repository

Site gates, tools, DoD — no org pack **bodies**, only **pins** and id lists.

## Archive egress (partition 4)

EKB on close when configured. Durable org lessons → `evolve keep` → org pack git.

## Kind × where bodies live

| Kind | Danceiny/harness (`data/`) | Org pack git | Site |
|------|----------------------------|--------------|------|
| craft | ✓ playbooks | org extensions | — |
| stack | only if added here via harness PR | ✓ usual case | — |
| domain | — | ✓ `domains/shared` + `custom` | cite only |
| site | — | — | `.harness/` |

Cross-org stack/domain in harness **same repo** only when maintainers promote generic pieces via
PR — never a second pack remote for “universal”. Industry-shaped rules stay in org pack
`domains/shared/` until such a promote.

## Terms

| Term | Meaning |
|------|---------|
| **组织 pack** | One org remote — **not** in Danceiny/harness |
| **可管理** | Pin, sync, manifest, cache, creator — harness CLI |
| **通用** | **Same repo** as harness kernel (`rust/data`), not a sibling packs git |
| **`general` in evolve** | Craft **kind** alias |

## Locked

| # | Decision |
|---|----------|
| 1 | 跨组织通用 = **only** Danceiny/harness (`rust/data`); **no** separate universal pack repository. |
| 2 | 组织通用 = **one org pack git** per org; harness manages; never copied into harness source or product trees. |
| 3 | Product repos pin org `rev` + ids only. |
| 4 | Four partitions; runtime hot, archive cold. |

## Related

- [Meta harness](meta-harness.md) — org-level self-iteration under the universal core
- [Enterprise R&D stack](enterprise-stack.md) — connect IM, CI, planning, data, org CLIs
- [Configuration](configuration.md) — `[packs]` on project
- [Methodology](methodology.md)
- [Architecture](architecture.md)