# Task ids

[简体中文](task-ids.zh-CN.md)

Task ids are **filesystem paths** under `$HARNESS_HOME/tasks/<id>/` and appear in journal,
evidence, EKB, and `harness task focus`. They are chosen for **semantic readability** (humans and
agents grep and remember) and **recall efficiency** (prefix + index, not opaque UUIDs).

## Default shape (auto on `task new`)

```text
T-{project}-{YYYYMMDD}-{semantic-slug}[-{n}]
```

| Segment | Source | Recall role |
|---------|--------|-------------|
| `T` | constant | Distinguishes tasks from evidence `E-…` and other ids |
| `{project}` | `.harness/project.toml` `[project].id` (slug, max 16) | Scopes tasks per product/repo; `work` when no project |
| `{YYYYMMDD}` | creation day (engineer clock) | Sortable; aligns with `tasks/index.json` |
| `{semantic-slug}` | title → [`slugify`](../rust/src/util.rs) (max 32) | Reads like the work |
| `-{n}` | collision only (`2`, `3`, …) | Same project + day + title |

Example:

```text
T-payments-20260301-add-retry-to-the-payment-client
T-demo-20260301-add-retry-to-the-payment-client-2
```

Implementation: [`tasks::task_id_base`](../rust/src/tasks.rs).

## Slug rules

- Latin titles: lower case, non-alphanumerics → `-`, trimmed, length cap.
- **Non-Latin or very short title:** use **goal** slug if it has ≥3 Latin chars; else **8-hex
  digest** of the title (stable, lower collision than 6).
- **Title** remains the primary human recall field in `task list` / board; the id is a **handle**
  you can type partially.

## Resolving references

`harness task … <reference>` and APIs use [`tasks::resolve`](../rust/src/tasks.rs):

1. Exact `id` match  
2. Else **case-insensitive substring** on `id` **or** `title`  
3. Unique match wins; ambiguous → error listing candidates  

Prefer quoting the slug tail (`payment-client`) or full id in scripts.

## Index and search

`tasks/index.json` stores `id`, `title`, `state`, `root`, … — use **`harness task list`** /
**`board`** for title-first recall; use **`rg T-payments`** under `tasks/` for id-prefix sweeps.

Memory and OpenViking entries should cite **task id + title** in prose for dual recall.

## Inquiry ids (`task inquire`, parent must be `done`)

```text
{parent-id}-Q-{slug}[-{n}]
```

Same slug rules as forks. Prior answers live under the parent's `## Inquiry archive` and are injected
into the next inquiry's handoff. See [task lineage — post-close inquiry](task-lineage.md#post-close-inquiry-your-later-someone-asked-loop).

## Fork ids (`task fork`)

```text
{parent-id}-F-{slug}[-{n}]
```

Slug uses the same rules as the title segment (max **24** chars on forks). The `-F-` marker keeps
forks grep-prefixable under their parent. See [task lineage](task-lineage.md).

## Other ids (contrast)

| Kind | Pattern | Use |
|------|---------|-----|
| Evidence | `E-{YYYYMMDD}-{6 random hex}` | Sortable day, unique run |
| DoD items | `D1`, `D2`, … per task | Short, task-scoped |
| Memory files | slug of fact text | Readable under `memory/` |

## Future (optional)

- An option for `harness task new` to name the id stem by hand, for when the automatic slug is wrong (it must still be unique).
- Org policy max length / forbidden chars in `project.toml` `[tasks]` (0.5).

## Related

- [Concepts — Task](concepts.md)
- [Data organization](data-organization.md) — runtime partition