# Organization harness — layering

**非通用 harness** is not a flat bag of skills. Meta harness **manages and creates** it through
**MECE layers** — same discipline as [skill kinds](skills-and-levels.md), plus **where in the org
pack tree** and **who may change which layer**.

## Three axes (orthogonal)

| Axis | Question | Values |
|------|----------|--------|
| **Kind** | What fails if this is wrong? | craft · stack · domain · site |
| **Domain scope** (domain only) | Industry vs org-product shape? | `shared` · `custom` (+ `extends`) |
| **Layer** (work / ownership) | What is the lowest level that can **own** the fix? | `task` … `platform` (P5–P9) |

Kind and scope live in **pack paths** and `manifest.toml`. **Layer** lives on **tasks**, brief,
EKB front matter, and **gates who may change** org-wide artifacts.

## Layer ladder (org seating)

Formal top is **`platform` (P9)** — portfolio, new domain ids, promote `custom`→`shared`, org-wide
gates. Map labels to your `project.toml` `[org.ladder]` (0.5); default names:

| Layer | Code (example) | Owns fixes at… | Typical org artifact |
|-------|----------------|----------------|----------------------|
| task | P5 | One task / one change | Task DoD, handoff |
| module | P6 | One module / package | Site `AGENTS.md` cites |
| system | P7 | One service or bounded system | Domain **custom** binding |
| cross_org | P8 | Multiple teams / systems | Domain **shared** in org pack |
| platform | P9 | Org portfolio, new domains | Manifest id, promote, `[packs].rev` policy |

**升维:** `task.layer` = lowest layer that can hold the fix. Root cause higher → **escalate**;
no down-level patch that closes the ticket while leaving platform debt.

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
`pack show` resolves the union needed for brief on that checkout.

## Meta harness × layers

| Meta action | Layer discipline |
|-------------|------------------|
| **Create** (`pack create`) | Scaffold declares **kind**, **scope**, **path**; creator fills at that layer only |
| **Manage** (`pack sync`) | Checkout whole remote; brief filters by project ids |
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