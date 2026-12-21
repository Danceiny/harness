# SELL-07 next-round re-measurement template

Use this template to record the next round's re-measurement of the **same metric** under the
**same frozen thresholds** (`FREEZE.json`, `rules.json`). The template is filled by
`experiments/sell-07/feedback.py remeasure`; do not edit the thresholds between rounds — a new
threshold is a new freeze with its own timestamp and digest.

## What is re-measured

- **Metric**: `first_qualified_delivery_rate_within_7d` (same definition as SELL-06: mature ISO-week
  cohorts only; immature cohorts listed and never counted; zero denominator gives `rate: null`).
- **Fixed design**: same audience, channel, harness version (`0.2.0`) and trial action
  (`sh experiments/sell-05/try.sh` → `sell05-try-ok`); only the variant and the campaign version
  change between rounds.
- **Baseline**: the round's decision record `results/decision.json` (its `next_round.baseline`
  names the variant, campaign version and rate to beat).
- **Minimum meaningful difference**: 10 percentage points (`FREEZE.json`
  `minimum_meaningful_difference_pp`).

## Verdicts (recorded on the re-measurement, one per arm)

| Verdict | Rule | What it records |
|---|---|---|
| `keep` | `(current_rate - baseline_rate) * 100 >= 10 pp`, both rounds have `>= 20` eligible users | Keep the variant: the change moved the same metric by at least the minimum meaningful difference |
| `revert` | `(current_rate - baseline_rate) * 100 <= -10 pp`, both rounds have `>= 20` eligible users | Revert the variant: the change moved the same metric down by at least the minimum meaningful difference |
| `insufficient` | any other case: `abs(delta_pp) < 10 pp`, or either round has `< 20` eligible users, or a denominator is 0 (immature cohorts only) | Insufficient evidence: do not keep or revert; wait for maturity or collect more eligible users, then re-measure |

The round-level verdict is `revert` if any arm is `revert`, else `insufficient` if any arm is
`insufficient`, else `keep`.

## Inputs

1. `next-round/events.jsonl` — individual events, schema `harness.sell.funnel.event/v1`, campaign
   version of the next round, `source` naming synthetic or the authorized import.
2. `next-round/impressions.jsonl` — aggregated impressions, schema
   `harness.sell.funnel.impressions/v1`.
3. `next-round/round.json` — schema `harness.sell.feedback.round/v1`:

```json
{
  "schema": "harness.sell.feedback.round/v1",
  "round_id": "sell07-dry-run-r2",
  "issue": "Danceiny/harness#38",
  "opportunity_id": "opp-parallel-verify-wait",
  "provenance": "synthetic",
  "as_of": "2026-12-28T12:00:00Z",
  "fixed": {
    "audience": "tech leads of small teams (2-5 engineers) running 2-4 coding agents in parallel worktrees on one repository (SELL-05 positioning v1 hypothesis)",
    "channel": "github",
    "harness_version": "0.2.0",
    "trial_action": "sh experiments/sell-05/try.sh",
    "expected_output": "sell05-try-ok"
  },
  "arms": [
    {
      "variant": "B-locate-the-wait",
      "campaign_version": "sell07-2026-w51-b",
      "events": "events.jsonl",
      "impressions": "impressions.jsonl",
      "signals": {
        "restatement": null,
        "trial_runs": {"started": 20, "reached_expected_output": 20, "failed": []}
      }
    }
  ]
}
```

`provenance` is `synthetic` (only synthetic sources allowed in every arm) or `authorized_import`
(no synthetic sources allowed — the two are never mixed).

## Command

```sh
python3 experiments/sell-07/feedback.py remeasure \
  --freeze experiments/sell-07/FREEZE.json \
  --rules experiments/sell-07/rules.json \
  --baseline experiments/sell-07/results/decision.json \
  --round experiments/sell-07/samples/next-round/round.json \
  --out experiments/sell-07/results/remeasure.json \
  --md experiments/sell-07/results/remeasure.md
```

Exit 0 writes the record; exit 1 refuses when the freeze check fails, the baseline was decided
under a different freeze digest, the fixed design differs from the frozen one, a variant is not a
frozen SELL-05 variant, or an arm has no baseline; exit 2 when a file cannot be read.

## Record format (`harness.sell.feedback.remeasure/v1`)

| Field | Meaning |
|---|---|
| `round_id`, `measured_at`, `provenance` | which round, when, synthetic or authorized import |
| `metric` | the metric name — must equal the baseline's `next_round.same_metric` |
| `freeze` | `frozen_at`, `freeze_digest`, `rules_sha256`, `minimum_meaningful_difference_pp`, `min_eligible_users_per_arm`, `verdicts` |
| `baseline_round_id` | the decision record this round is compared against |
| `arms[]` | per variant: `baseline` and `current` (numerator, denominator, rate, rate_percent), `delta_pp`, `verdict` (`keep` / `revert` / `insufficient`), `verdict_reason`, `outcome`, `action`, `owner`, `counterexample`, `evaluated` |
| `verdict` | round-level `keep` / `revert` / `insufficient` |
| `market_validation` | `status: open`, `todo`, `purchase_claimed`, `paid_evidence_users` — a trial is not a purchase; synthetic data keeps the market-validation TODO |

## Worked example (synthetic rehearsal)

`experiments/sell-07/samples/next-round/` is a synthetic rehearsal of this path on variant B
(`sell07-2026-w51-b`, as_of `2026-12-28T12:00:00Z`): 40 eligible, 12 qualified → **30.00%** against
the baseline **0.00%** (0/40) = **+30.00 pp**, at or above the 10 pp minimum → **keep**. The
rehearsal is synthetic; it does not make market validation pass and does not treat the trial as a
purchase. `results/remeasure.json` and `results/remeasure.md` are its recorded output.

## What to record after a real (authorized) round

1. Fill `next-round/round.json` with the round's real campaign version and provenance
   (`authorized_import`), and the signals (`restatement` from the SELL-05 restatement test,
   `trial_runs` from the timed trial's logs).
2. Run `remeasure` and commit `results/remeasure.json` / `results/remeasure.md`.
3. If the verdict is `keep` or `revert`, update the Builder schedule and say which variant changed
   and why; if `insufficient`, record what is missing (maturity, eligible users) and re-measure —
   do not lower the minimum meaningful difference after seeing the data.
