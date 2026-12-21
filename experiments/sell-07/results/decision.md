# SELL-07 decision record — sell07-dry-run-r1

- decided_at: 2026-12-21T17:34:51Z
- provenance: **synthetic** (synthetic dry run only; not market validation)
- freeze: frozen_at 2026-12-21T16:54:00Z, digest `2cfe99bfebc57ecbf5f99f45095d24bdf0b26ef9058b1668cb799a2ef9561141`
- status: **decided**
- outcome: **delivery_failure** → action **candidate_for_25**
- owner: RSI (research queue #25); Builder accepts or rejects the engineering suggestion
- arm: B-locate-the-wait (arms with this outcome: B-locate-the-wait)
- counterexample: The unqualified attempts were rejected for reasons unrelated to the product (reviewer error, duplicate submission, or a generator bug); then the failure is a measurement artifact and the action is to re-measure, not a #25 candidate.
- schedule change: next Builder schedule: file Q-sell07-6551e9c5 in the #25 research queue with a bounded experiment budget (1 worker-session); stop expanding variant B-locate-the-wait until the candidate is reviewed

## Role responses

- Seller judgment: Synthetic dry run: Seller reads the funnel report and judges where each arm stalls — A converts at 50.00% (21/42) so there is a demand signal; B converts 0/40 with 18 unqualified attempts, so B stalls at real delivery, not at the message or the launch.
- Builder response: **accept** — Builder accepts the engineering suggestion for B: a bounded experiment (1 worker-session) on first-qualified-delivery onboarding for variant B, to be filed in the #25 research queue; A keeps its variant for a next-round re-measurement with no schedule change.
- RSI check: **confirmed** — RSI re-ran funnel.py on both arms and feedback.py check-freeze: sources are synthetic only, mature cohorts only are counted (W51 immature: 6 in A, 5 in B), no paid events exist and no trial is treated as a purchase.

## Arms

| Variant | Campaign | Eligible | Qualified | Rate | Unqualified | Immature | Outcome | Action |
|---|---|---|---|---|---|---|---|---|
| A-coordination-cost | sell07-2026-w48-a | 42 | 21 | 50.00% | 4 | 6 | demand_signal | continue_next_round |
| B-locate-the-wait | sell07-2026-w48-b | 40 | 0 | 0.00% | 18 | 5 | delivery_failure | candidate_for_25 |

## Evaluated rules per arm

### A-coordination-cost
- [ ] understanding_gap: restatement test did not run (no reader data)
- [ ] launch_failure: trial runs: 1 started, 1 reached the expected output, 0 failed
- [ ] delivery_failure: eligible 42 (min 20), qualified 21, unqualified attempts 4 (ratio 0.0952, max 0.25)
- [ ] insufficient_evidence: eligible 42 (min 20), immature users 6
- [ ] no_demand_evidence: eligible 42, qualified 21, unqualified attempts 4
- [ ] weak_demand: rate 0.5000 vs demand signal threshold 0.30
- [x] demand_signal: rate 0.5000 vs demand signal threshold 0.30

### B-locate-the-wait
- [ ] understanding_gap: restatement test did not run (no reader data)
- [ ] launch_failure: trial runs: 1 started, 1 reached the expected output, 0 failed
- [x] delivery_failure: eligible 40 (min 20), qualified 0, unqualified attempts 18 (ratio 0.4500, max 0.25)
- [ ] insufficient_evidence: eligible 40 (min 20), immature users 5
- [ ] no_demand_evidence: eligible 40, qualified 0, unqualified attempts 18
- [ ] weak_demand: rate 0.0000 vs demand signal threshold 0.30
- [ ] demand_signal: rate 0.0000 vs demand signal threshold 0.30

## Market validation

- status: open, todo: True, purchase_claimed: False, paid_evidence_users: 0
- only simulated data in this round: market validation remains a TODO and a trial is not a purchase

## Candidate for #25

- id: Q-sell07-6551e9c5, source_kind: repeated-failure, target: Danceiny/harness#25
- hypothesis: a first-qualified-delivery onboarding or task-template fix on variant B-locate-the-wait removes the delivery failure seen in 18 of 40 eligible trial users (0 qualified, 18 unqualified attempts)
- falsification: with the proposed onboarding or task-template fix, the same metric on the same variant and channel reaches at least 20 eligible users with no unqualified ratio above 0.25 and a non-zero qualified rate; if the unqualified attempts persist, the failure is not onboarding

## Next round

- re-measure the same metric `first_qualified_delivery_rate_within_7d` at as_of 2026-12-28T12:00:00Z against baseline sell07-2026-w48-b (0/40)
- template: `experiments/sell-07/next-round-template.md` (verdicts: keep / revert / insufficient)
