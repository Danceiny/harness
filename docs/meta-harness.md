# Meta harness — manage & create org harness

[简体中文](meta-harness.zh-CN.md)

## Thesis

**通用 harness** (Danceiny/harness: kernel + `rust/data`, 与内核同仓) is the **meta
harness**. Its job is to **manage** and **create** each organization's **非通用 harness** — the
org-specific layer engineers actually run against (org pack git, pins, loaded skills, evolution,
bridges to the enterprise stack).

| | Meta（通用） | Object（非通用 / 组织） |
|---|-------------|-------------------------|
| **What** | One binary + 通用 playbooks/templates/economics/evolve/RSI | Per-org **pack remote**, `project.toml` pins, engineer homes, site tools |
| **Meta does** | **Manage** lifecycle + **create** new org corpora | Execute tasks under hooks, DoD, auth |
| **Bytes live** | Harness repo `data/` only | Org pack git (+ site in product repos) |

Meta harness **does not** absorb org bodies into its source tree. It **operates on** org harness as
a first-class object — **layered** (kind, domain scope, pack tree, P5–P10 ownership), not a flat
corpus. See [org layers](org-layers.md).

See [data organization](data-organization.md) for partitions; [enterprise stack](enterprise-stack.md)
for R&D bridges.

---

## What counts as “非通用 harness”

One organization's **object harness** is the combination of:

- **Org pack git** — layered tree: `craft/`, `stacks/`, `domains/shared|custom/`, `bindings/` ([org layers](org-layers.md))
- **Pins** — `[packs] remote` + `rev`, `domains` / `stacks` ids in each product
- **Runtime** — engineers with `HARNESS_HOME`, tasks, evidence, journal
- **Site** — per-repo `.harness` gates and generated tools
- **Optional** — EKB archive, H1 ops catalogue entries, integrated agents

Meta harness is the **only** supported way to **stand up**, **update**, and **iterate** that bundle
without forking the kernel.

---

## Manage（管理）

Meta harness **manages** org harness over its whole life:

| Area | Mechanism |
|------|-----------|
| **Materialize** | `harness packs sync` → `$HARNESS_HOME/packs/org/<project>/<rev>/`, read-only; offline uses the cached copy and says so |
| **Truth** | `manifest.toml` — ids, kind, scope, path; `harness packs list` / `harness packs show`; `harness packs check` validates it |
| **Roll-out** | Tag org remote → bump `project.toml` `[packs].rev` → sync on engineers |
| **Prove & keep** | `evolve list` → `replay` \| `settle` → `keep` \| `revert` → org pack or site |
| **Fitness** | `economics score`, ΔScore on keep / `rsi adopt --baseline` |
| **Outer search** | `rsi check` / `rsi adopt` — no `auto_adopt` |
| **Cold → hot** | EKB on close → refine → `evolve keep` into org pack |
| **Stack** | `integrate`, `doctor`, `[notify]` / `[archive]`, `harness x` + H1 ops |
| **Gates** | Auth scenarios, layer escalation (P9 for portfolio / promote) |

Managing means: visible pins, valid manifests, synced checkouts, evidence-backed changes, human
gates on irreversible steps — not silent edits to org remotes or grants.

```text
signals → evolve / RSI → prove → keep → org pack | site
                              → tag + rev bump → `harness packs sync`
```

---

## Create（创造）

Meta harness **creates** new org harness corpora from **generic** scaffolding only in the kernel:

| Step | Command / artifact |
|------|---------------------|
| 1. Shape | `harness template pack-repo` \| `pack-domain` \| `pack-stack` |
| 2. Fill | `harness packs new <name>` writes a minimal pack from the shipped templates (declaring **kind**, **scope** and the **layer** path) and checks it; `harness template pack-*` stays for a by-hand start |
| 3. Publish | Org pack remote; `manifest.toml` with MECE ids (5–9 per level where possible) |
| 4. Bind | `project.toml` — `[packs].rev` + **subset** of `domains` / `stacks` for this repo |
| 5. Run | Engineers run `harness packs sync`; the brief loads the declared org ids atop 通用 data, inside its `[brief] max_chars` budget |

**Create** never targets Danceiny/harness for org content. **Universal** method changes stay harness
同仓 PRs; **org** content is always born in the org pack remote.

Org onboarding: [enterprise stack — checklist](enterprise-stack.md#onboarding-checklist-org).

---

## Keep routing (meta writes → object)

| Target | Lands in |
|--------|----------|
| 通用 craft (`general`) | Harness `playbooks/` — maintainer PR only |
| Org craft / stack / domain | Org pack paths via `evolve keep --kind …` |
| Site tool / check | `.harness/tools`, `[[dod.item]]` |
| RSI `pack:*` (0.5) | Owner decision → org pack worktree |

---

## 0.2 vs 0.5

| Capability | 0.2 | 0.5 |
|------------|-----|-----|
| Manage: evolve, economics, RSI | ✓ partial | + org pack keep paths |
| Manage: pack sync, manifest | ✓ (`harness packs sync`, `check`) | ✓ |
| Create: pack templates | ✓ in `data/templates` | ✓ |
| Create: pack create + creator | ✓ (`harness packs new`) | ✓ |
| Manage: EKB → keep | — | archive adapter |

---

## Related

- [Org layers](org-layers.md) — kind × scope × layer × pack tree × governance
- [Data organization](data-organization.md) — two homes: harness 仓 + org pack
- [Enterprise R&D stack](enterprise-stack.md)
- [RSI adapter](rsi-adapter.md)
- [Economics](economics.md)
- [Skills and levels](skills-and-levels.md)
- [Integrations](integrations.md)