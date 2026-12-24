# Seller demo draft — {{OPPORTUNITY_ID}}

**SIMULATED DEMO — offline, no network, no telemetry, no customer contact.**

Audience: engineering teams running several coding agents in parallel worktrees on one repository.

## Start

From the repository root, run the one reproducible action:

Try: sh experiments/sell-04/demo_try.sh

## Expected output

Expected: sell04-demo-ok

## Failure handling

- Non-zero exit or a different line: stop the demo, keep the output, and cite the measurement evidence `{{EV_MEASURE}}` when reporting.
- If the script is missing, check that `experiments/sell-04/` is present in this checkout.

## Rollback

Nothing is written outside a scratch `mktemp` directory; remove it with `rm -rf` if a run is interrupted. No account, no state and no remote was changed.

## Evidence

- Measurement (a synthetic model of the pre-fix fixed seat, not the #18 measurement; the real #18 numbers are in `experiments/rsi-006/results/full-gate-metrics.json`): `{{EV_MEASURE}}`
- Demo draft check: `{{EV_DEMO}}`
