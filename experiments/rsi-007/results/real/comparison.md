# RSI-007 comparison — REAL

Baseline (shared): **2/3** passed, cost $0.4626 (1 timed-out attempt(s) cost unreported), wall 501.1 s.

| Arm | Outcome | Candidate | Passed | Failure rate | Meta calls (USD) | Candidate evaluations (USD) | Cost beyond shared baseline (USD) | Task attempts stopped by a cap | Human interventions | rsi check |
|---|---|---|---|---|---|---|---|---|---|---|
| direct-proposal | regressed | cand_rsi007_direct | 1/3 (Δ -1) | 0.6667 | 1 ($0.0572) | 1 ($1.3806; 3 task attempts) | 1.4378 | 0 timed out, 1 max-turns, 1 max-budget | 0 | ok |
| ace | no-improvement | cand_rsi007_anchor | 2/3 (Δ +0) | 0.3333 | 2 ($0.0647) | 2 ($1.0238; 6 task attempts) | 1.0885 | 2 timed out, 0 max-turns, 0 max-budget | 0 | ok |

## Candidate diffs

### direct-proposal (cand_rsi007_direct)

```diff
{
 "add": [
  "Before changing a default, limit, threshold, or schema field, inventory every place it is defined or described (config default, fallback literal, validator, template/skeleton, docs) and update them together; add a test that exercises the default path rather than an explicit override.",
  "For paired write/read or install/check flows, test round-trip and idempotency: the checker must read the same field and unit the writer writes, and a second run on an already-configured target must be a no-op.",
  "When a task names several settings, files, or behaviors, turn them into an explicit checklist before editing and verify each item against the final diff; do not stop after fixing the first duplicate or default."
 ],
 "replace": [],
 "remove": []
}
```

### ace (cand_rsi007_anchor)

Candidate diff: none — ACE nominated the anchor, so the shipped playbook is unchanged.

Round proposals considered and rejected by ACE:
- round 0 (cand_1): add=9, replace=0, remove=0
- round 1 (cand_2): add=0, replace=0, remove=0

