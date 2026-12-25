---
name: seller-workflow
kind: domain
scope: custom
extends: []
load_when: Turning a customer problem into engineering tasks, evidence and a decision with one opportunity_id (issue #35, SELL-04)
---

# Domain pack — Seller workflow

One opportunity record (schema `harness.sell.opportunity/v1`, validated by
`experiments/sell-04/validate_opportunity.py`) links one `opportunity_id` to its audience, problem
source, hypothesis, owner, budget, experiment, tasks, evidence, trial result, validations and
decision. The workflow uses the existing harness commands — task, handoff, evidence, ask — and
keeps channel logic out of the Rust core.

## Invariants

- **One id, one record.** Every link (tasks, evidence, trial, decision) names the same `opportunity_id`.
- **No source, no opportunity.** A record without a problem source (issue, interview, public_feedback,
  ticket, observation) returns to investigation; nothing downstream is claimed.
- **No evidence, no effect claim.** An effect claim, or a passed validation, needs recorded evidence ids.
- **No authorization, stays in draft.** Until the owner authorizes it, the trial is not started, user and
  paid validation are not started, no effect claim is made and the decision is pending.
- **Three ledgers, never merged.** Technical pass, user validation and paid validation are recorded
  separately. A simulated trial is listed separately and never counts as user validation.
- **Internal refactors may skip the market steps.** `kind = "internal_refactor"` may set user and paid
  validation to `not_applicable`; an external opportunity may not.
- **A pending measurement is a placeholder, not a result.** A metric not measured yet stays `pending` with
  `value: null` and a note `待 #18 实测`; only a numeric value backed by recorded evidence makes a metric
  `recorded`. (The worked example's four #18 metrics were pending until 2026-12-24 and are now recorded
  from `experiments/rsi-006/results/full-gate-metrics.json`, each with its evidence ids.)
- **Re-running creates no duplicate record.** A task whose title already exists for the same
  opportunity is reused; the run reports it instead of calling `harness task new` again.

## Failure modes

- Treating a simulated trial as user validation, or a technical pass as a paid validation.
- Starting a trial or publishing results before the owner has authorized it.
- Losing the link between the opportunity and the task/evidence ids that prove it.

## Falsifiers

A record that validates while a passed validation or effect claim cites no recorded evidence, or
while an unauthorized opportunity has a completed trial or a non-pending decision.

## Harness commands that enforce this

- `harness task new` / `harness task relate` — the tasks of the opportunity and their links.
- `harness checkpoint` / `harness handoff` / `harness handoff --check` — the handoff, its resume state, and
  the check that it is current and portable before a successor resumes from it.
- `harness prove` — the recorded evidence ids cited by the record.
- `harness ask add` / `harness ask send` / `harness ask answer` — the owner's authorization.
- `python3 experiments/sell-04/validate_opportunity.py <record>` — the rules above (outside the binary).
