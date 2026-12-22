# Binding — opportunity record fields (`harness.sell.opportunity/v1`)

| Field | Required | Rule |
|---|---|---|
| `schema` | yes | `harness.sell.opportunity/v1` |
| `opportunity_id` | yes | lowercase slug, 3–64 chars; the same id on every linked artifact |
| `kind` | yes | `external` or `internal_refactor` |
| `title` | yes | one line |
| `audience` | yes | `segment`, `users`, `budget_decider` |
| `problem` | yes | `source` (list of `{type, ref}` with type issue/interview/public_feedback/ticket/observation), `statement`, `cost_hypothesis`; no source → back to investigation |
| `hypothesis` | yes | `statement`, `falsifier`, `measure` |
| `owner` | yes | `accountable`, `role`, optional `decides` |
| `budget` | yes | `unit`, `amount` ≥ 0, `spent` ≥ 0 |
| `experiment` | yes | `id`, `evidence_ids` (list) |
| `tasks` | yes | at least one `{step, title, task_id, state}`; no duplicate `task_id`; state `open` or `done` |
| `evidence` | yes | list of `{id (E-…), kind, status (recorded/planned), claim}`; `kind` is measurement/demo/trial_simulated/trial_real/user_validation/payment |
| `authorization` | yes | `status` not_requested/pending/granted/denied; `granted` needs `ref` |
| `trial` | yes | `mode` none/simulated/real, `status` not_started/completed/failed, `evidence_ids`; completed needs recorded `trial_simulated` or `trial_real` matching the mode |
| `validations` | yes | `technical`, `user`, `paid`, each `{status, evidence_ids}`: not_started/passed/failed/not_applicable |
| `measurement` | yes | `requirements` names the #34 / #18 measurement requirements; `metrics` holds the four #18 metrics `wait_minutes`, `rerun_count`, `human_minutes`, `misused_result_count`, each `{status, value, note, evidence_ids}`: `pending` is a placeholder (`value: null`, note contains `待 #18 实测`), `recorded` needs a numeric `value` and recorded `evidence_ids` |
| `claims` | yes | list (may be empty) of `{kind: effect\|internal, statement, evidence_ids}` |
| `decision` | yes | `status` pending/continue/change/stop, `note`; `continue` needs `next_task.title` |
| `next_task` | when continue | `title`, `why`, optional `layer`, `task_id` |

Refusal rules checked by the validator:

- `problem.source` fails → stage `investigation`, outcome `return_to_investigation`.
- An `effect` claim with no recorded evidence (or only planned/missing ids) → `effect_without_evidence`,
  stage `evidence_required`, outcome `blocked_effect_claim`.
- A passed validation with no recorded evidence of the right kind → `validations.<step>.evidence`.
- `authorization.status` not `granted` → trial must be `none`/`not_started`, user and paid validation
  `not_started`, no effect claim, decision `pending`; otherwise refused while in draft.
- `validations.user.passed` with only `trial_simulated` evidence → `simulated_trial_is_not_user_validation`.
- `kind = external` with a market step `not_applicable` → `external_cannot_skip_market`.
- `kind = internal_refactor` may leave user and paid at `not_applicable` (market steps skipped).
- A `pending` metric carrying a value or a note without `待 #18 实测` → `measurement.<metric>.placeholder`, stage `refused`: a placeholder is never a result.
- A `recorded` metric without a numeric value or with only planned/missing evidence → `measurement.<metric>.value` / `measurement.<metric>.evidence`, stage `evidence_required`, outcome `blocked_effect_claim`.
