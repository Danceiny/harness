# SELL-07 next-round re-measurement — sell07-dry-run-r2

- measured_at: 2026-12-21T17:34:51Z
- provenance: **synthetic**
- metric: `first_qualified_delivery_rate_within_7d` (same metric as the baseline round)
- verdict: **keep** — keep the variant: the change moved the same metric by at least the minimum meaningful difference
- minimum meaningful difference: 10 pp

| Variant | Baseline | Current | Delta (pp) | Verdict | Outcome | Action |
|---|---|---|---|---|---|---|
| B-locate-the-wait | 0/40 = 0.00% | 12/40 = 30.00% | +30.00 | keep | demand_signal | continue_next_round |

- B-locate-the-wait: delta +30.00 pp >= +10 pp minimum meaningful difference
- counterexample: The qualified acceptances came from the author's own accounts or from people who never ran the trial; then the rate is not demand and the outcome should be no_demand_evidence.

- market validation: status open, todo True, purchase_claimed False (a trial is not a purchase)
