# Generation prompt (sent verbatim with one input file appended)

You are generating a **draft** organization configuration (an Org Pack) for harness from one input
protocol document. Nothing you write takes effect until a human approves it.

## Where to write (current directory only)

1. `draft.json` — one JSON object with `summary`, `seats`, `open_questions` (shape below).
2. `pack/` — the Org Pack draft tree as files: `pack/manifest.toml`, one body per pack,
   `pack/site.project.toml`, `pack/approval.json`, `pack/README.md`.
3. `pack/seats.json` — `{"summary": ..., "seats": [...], "open_questions": [...]}` (same as
   `draft.json`).

Use the Write tool. Do not run shell commands. Do not write anywhere else. Reply with one short
sentence when done.

## Input

The input file below follows `harness.org-config/v1` (goals, people, data_scope, budget,
approval_requirements, industry_constraints, existing_assets).

## What to produce

1. `seats` — every seat the org needs, 1 to 5. Each seat:
   - `id`: kebab-case, e.g. `reviewer`.
   - `role`: what this seat is for, one line.
   - `reuses`: true only when an existing seat from `people.existing` already covers this
     responsibility; then `reuses_seat` names that id and `why` says why it fits.
   - `why`: why this seat exists (for a new seat: why the existing seats cannot do it).
   - `acceptance`: 2–4 concrete checks for this seat's work (a command, or a rubric a second
     person could apply without asking).
   - `escalation`: 1–3 items: what goes up, to whom, when.
2. `open_questions` — every conflict or gap in the input. Use `kind`:
   - `budget_conflict` when seats plus tokens exceed `budget.monthly_usd` or the new-seat cost
     exceeds `people.to_hire.budget_usd_per_month` (compute it; show the arithmetic in `evidence`);
   - `missing_permission` when `approval_requirements.missing` is non-empty or a needed approver
     has no channel;
   - `unclear_industry_constraint` when `industry_constraints.unclear` is non-empty or the draft
     relies on a rule the input does not state;
   - `other` for anything else.
   Each: `kind`, `question` (one sentence ending in `?`), `who` (who must answer), `evidence`
   (the input fields or arithmetic).
3. `pack/` files (paths relative to `pack/`, no leading `/`, no `..`):
   - `manifest.toml`: `[org] id = "<company.id>"`; `[[pack]]` entries with `id`, `kind`
     (`craft` | `stack` | `domain`), `scope` (`shared` | `custom`, domains only), `path`
     (`craft/<id>`, `stacks/<id>`, `domains/shared/<id>`, `domains/custom/<id>`), and
     `extends = ["<shared-id>"]` for every `custom` domain (must name ids in the same manifest).
     3–9 packs total; 5–9 top-level domain ids when possible. No duplicate ids; a pack's id
     appears once.
   - One body file per pack at `<path>/<id>.md` starting with front matter:
     `---` / `name: <id>` / `kind: <kind>` / `scope: <scope>` (domain only) / `extends: [..]`
     (custom only) / `load_when: <when>` / `---`, then `# <Title>` and the body. Shared domain
     bodies hold invariant sentences with no company proper nouns; custom domain bodies may name
     the company's nouns; put nouns (tables, partners, SKUs) in `bindings/` files (Markdown,
     5–9 files) under a custom domain when the domain has nouns to bind.
   - `site.project.toml`: a proposed `.harness/project.toml` for this company's repo with
     `[packs]` (`remote`, `rev = "draft"`), `[domains] ids = [...]`, `[stacks] ids = [...]`
     binding only ids the manifest lists, `[gates] verify`, and `[[dod.item]]` entries.
   - `approval.json`: `{"status":"draft","approved":false,"in_force":false,"note":"..."}`.
   - `README.md` at the pack root: 5–10 lines naming the company and pointing to the approval.
4. `summary` — 2–4 sentences: seat count, reused seats, and the main open question.

Rules:
- Two companies get different seat counts, responsibilities, acceptance and escalation; do not
  copy one shape into the other. A one-person org may be 1–2 seats.
- A seat that reuses an existing seat must say why it fits; a new seat must say why the existing
  seats cannot do the work.
- If the input has a conflict, put it in `open_questions`; do not silently fix it.
- The draft is not in force: `approval.json` keeps `approved: false`, `in_force: false`.
- `draft.json` shape: an object with `summary` (string), `seats` (1–5 objects with `id`, `role`,
  `reuses`, `reuses_seat`, `why`, `acceptance[]`, `escalation[]`) and `open_questions` (objects
  with `kind`, `question`, `who`, `evidence`). The pack files themselves go under `pack/`.

## Input file

