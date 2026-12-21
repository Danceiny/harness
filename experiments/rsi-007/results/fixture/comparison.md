# RSI-007 comparison — SIMULATED (fixture)

Baseline (shared): **0/3** passed, cost $0.0 (0 timed-out attempt(s) cost unreported), wall 0.75 s.

| Arm | Outcome | Candidate | Passed | Failure rate | Meta calls (USD) | Candidate evaluations (USD) | Cost beyond shared baseline (USD) | Task attempts stopped by a cap | Human interventions | rsi check |
|---|---|---|---|---|---|---|---|---|---|---|
| direct-proposal | improved | cand_rsi007_direct | 2/3 (Δ +2) | 0.3333 | 1 ($0.0) | 1 ($0.0; 0 task attempts) | 0.0 | 0 timed out, 0 max-turns, 0 max-budget | 0 | ok |
| ace | improved | cand_rsi007_cand_2 | 2/3 (Δ +2) | 0.3333 | 0 ($0.0) | 2 ($0.0; 0 task attempts) | 0.0 | 0 timed out, 0 max-turns, 0 max-budget | 0 | ok |

## Candidate diffs

### direct-proposal (cand_rsi007_direct)

```diff
{
 "add": [
  "Make the minimal edit before reading further.",
  "Run one narrow test."
 ],
 "replace": [],
 "remove": []
}
```

### ace (cand_rsi007_cand_2)

```diff
--- a/rust/data/playbooks/testing.md
+++ b/rust/data/playbooks/testing.md
@@ -37,3 +37,7 @@
 - Weakening an assertion, adding a retry or a skip to pass → fix the cause or report red.
 - Muting a noisy alert → fix its cause or retune it with a stated reason; a removed alert is a blind spot.
 - Tests sharing a fixed temp path, port or database → isolate per test.
+
+## Learned playbook
+- Run one narrow test.
+- Make the minimal edit before reading further.

```

