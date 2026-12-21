# Skills and levels

[简体中文](skills-and-levels.zh-CN.md)

Three **orthogonal** axes for any harness (通用 meta + 组织 object):

| Axis | Doc |
|------|-----|
| **Partition** (where bytes live) | [data organization](data-organization.md) |
| **Kind** (craft / stack / domain / site) | Below |
| **Layer** (P5–P9 ownership on work) | Below + [org layers](org-layers.md) |

Meta harness [manages & creates](meta-harness.md) the org side **with layering** — not a flat pack dump.

## Skill kinds (MECE)

| Kind | One-sentence boundary |
|------|------------------------|
| **craft** | Method and judgment independent of language and business |
| **stack** | Pitfalls of a language, runtime, or framework |
| **domain** | Invariants of a problem domain |
| **site** | How *this* repository runs verify, ops, and gates |

**Domain scope** (org pack only): **shared** (行业通用域) vs **custom** (定制域, `extends` shared).

Litmus: strip org nouns — still binds outsiders in the industry? → shared. Needs your schema/partner?
→ custom. Mixed → two artifacts.

`general` in CLI/`evolve` = **craft kind** alias, not “org-wide”.

## Where bodies live

| Kind | Danceiny/harness `data/` | Org pack git | Site |
|------|--------------------------|--------------|------|
| craft | ✓ | extensions under `craft/` | — |
| stack | if promoted via harness PR | `stacks/<id>/` | — |
| domain | — | `domains/shared|custom/` | cite |
| site | — | — | `.harness/` |

## Layer ladder (P5–P9)

Lowest layer that can **own** the fix (on `task.layer`):

| Layer | Owns |
|-------|------|
| `task` | Single task change |
| `module` | Module / package |
| `system` | One service or bounded system |
| `cross_org` | Multiple teams |
| `platform` | Org portfolio, domains, pack manifest (P9) |

**Problem identification:** fix at `task.layer`; higher root cause → **escalate** — no down-level
patch to close. Org pack **promote** and new domain ids → **platform** gate.

Full org pack tree, binding, and governance per layer: [org layers](org-layers.md).