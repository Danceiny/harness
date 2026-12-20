# Case: HotelByte as an org pack

How [skills and levels](skills-and-levels.md) attach to the HotelByte monorepo family
without stuffing hotel invariants into the harness kernel.

**Pack git:** organization knowledge lives in a **separate repo** (`hotelbyte-agent-packs` or
equivalent), pinned by `.harness/project.toml` — see [data organization](data-organization.md).

**Task archive:** hot tasks stay in the engineer home; **closed** tasks publish to the **enterprise
knowledge base** (Feishu Docs / company equivalent) for search and refinement — not only on disk
under `HARNESS_HOME`.

## Domains and stacks

Domain packs split **shared** (行业通用域) vs **custom** (HotelByte 定制域). New lessons
default to custom; promote to shared only after noun-strip + second witness + falsifier
(see [skills-and-levels](skills-and-levels.md)).

| Pack id | Kind / scope | Shared by | Notes |
|---------|--------------|-----------|-------|
| `payments` | domain **shared** | any payments product | Hold/release, integer money — no HotelByte nouns |
| `hotelbyte-payments` | domain **custom**, `extends=payments` | `hotel-be` trade/payment | Wallet table pairing, loss-control policy |
| `hotel-distribution` | start **custom**; peel shared later | `hotel-be`, `hotel-fe`, adapters | First wave: keep custom; extract shared mapping rules in wave B |
| `go` | stack | `hotel-be` and Go submodules | Mutex, context, mockey — not site |
| `typescript` | stack | `hotel-fe` | Exhaustive unions, portal contracts |

Site stays in each repo's `.harness/` (`make verify`, `make dod-check`, FE pnpm gates).

## Ladder (P5–P9)

HotelByte uses `org.ladder.id = "alibaba-p-series"` with **platform → P9**. Full seating,
bug-layer evidence, and coaching rules live on the hotel-be branch
`claude/harness-org-structure-8947eb` (`docs/agent-guidance/team/org.md`,
`bug-layers.md`). That draft stopped at P8; harness **raises the formal top to P9**:

- **P8** — coordinate cross-repo / cross-agent delivery (release train, claim order).
- **P9** — technical shape of new product models, invent/retire domain packs, org-wide
  verification cost curve; human owner keeps irreversible acts.

First P6 seats to staff (from defect density): `build/`+scripts, `user/`, `search/`+`content/`,
`trade/`, `payment/`.

## Skill placement examples

| Artifact in hotel-be today | Kind |
|----------------------------|------|
| harness playbooks / `tdd` / `code-review` method | craft |
| Go vet / mutex lessons; mockey gcflags habit if tool-wide | stack=`go` |
| `supplier-*`, wallet oncall, CheckAvail empty-result bans | domain |
| `go_slot.py`, portal playwright recipes, DDL approval path | site |

## What this case does *not* do

- Merge the whole org-structure branch in one step.
- Relabel all `.shared/skills` in one pass.
- Hard-block under-grade dispatch (coaching first).
