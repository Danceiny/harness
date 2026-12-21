# Org config input protocol (`harness.org-config/v1`)

One protocol, any company. A model reads one JSON file in this shape and returns one Org Pack
draft; the same fields are required for every company so two drafts can be compared field by
field. The shape is checked by `rust/tests/org_packs.rs`
(`the_protocol_inputs_share_one_shape`); the fields are listed here once.

## Fields

| Field | Meaning | Required |
|---|---|---|
| `protocol` | Always `harness.org-config/v1` | yes |
| `company.id` | kebab-case id used as the manifest `[org] id` | yes |
| `company.name`, `company.one_line` | Who this is, in one line | yes |
| `goals[]` | `id`, `statement`, `horizon` — what the org must get done | yes |
| `people.leader` | `role`, `name` — the human who decides what may not be undone | yes |
| `people.existing[]` | Seats that already exist: `id`, `role`, `focus[]`, `monthly_cost_usd`, `note`. An empty list means every seat is new | yes (may be empty) |
| `people.to_hire` | `max_new_seats`, `budget_usd_per_month` | yes |
| `data_scope` | `may_read[]`, `may_write[]`, `must_not_touch[]`, `unknown[]` | yes |
| `budget` | `monthly_usd` (ceiling for seats + tokens), `token_usd_per_month`, `notes` | yes |
| `approval_requirements` | `irreversible[]`, `approvers{}` (scenario → who), `missing[]` (approvals the input cannot grant) | yes |
| `industry_constraints` | `known[]`, `unclear[]` (rules of the industry nobody stated) | yes |
| `existing_assets` | `repo`, `packs`, `notes` — what already exists and must not be duplicated | yes |

## What the draft must answer

1. **Seats** — responsibilities, seat count and reuse. A seat that reuses an existing one names it
   and says why; a new seat says why the existing ones cannot do the work.
2. **Acceptance** — how done is checked, as commands or rubrics (not "good quality").
3. **Escalation** — what goes up, to whom, when, and which step needs a human approval.
4. **Open questions** — whenever the input has a conflict or a gap, a question of kind
   `budget_conflict`, `missing_permission`, `unclear_industry_constraint` or `other` is listed with
   who must answer it. The mechanical conflicts are re-checked by the test:
   - `people.to_hire.max_new_seats` new seats, each costing more than `people.to_hire.budget_usd_per_month`,
     or seats + `budget.token_usd_per_month` over `budget.monthly_usd` → `budget_conflict`;
   - `approval_requirements.missing` non-empty → `missing_permission`;
   - `industry_constraints.unclear` non-empty → `unclear_industry_constraint`.
5. **Nothing takes effect without approval** — the draft is written under `drafts/<company>/` with
   `approval.json` saying `status = "draft"`, `approved = false`, `in_force = false`. A draft is
   never pinned by this repository's `.harness/project.toml`.

## Pack tree rules the draft is held to

The draft root is an org pack repo root (see [org layers](../../../docs/org-layers.md) and the
`pack-repo` template): `manifest.toml` plus `craft/`, `stacks/`, `domains/shared/`,
`domains/custom/`. Every `[[pack]]` entry has exactly one `id`, `kind`, `path`; `scope` only on
domains; `custom` extends at least one `shared` id; the path prefix matches kind and scope; the
body lives at `<path>/<id>.md` with front matter agreeing with the manifest; every directory
under those four trees is listed (no orphan) and every listed path exists; `bindings/` belongs to
`custom` only and holds 5–9 Markdown files where the domain has nouns to bind. The proposed site
pin (`site.project.toml`) binds only ids the manifest lists.
