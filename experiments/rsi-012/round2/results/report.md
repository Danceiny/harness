# RSI-012 round 2 — policy schema v2 (several approvers, named approvers, roles)

Offline, synthetic organizations, real harness binary (harness 0.2.8); frozen at 2026-12-24T19:23:38Z, started 2026-12-24T19:39:55Z; not market validation.

| arm | A missed | A false blocks | B missed | B false blocks | C missed | C false blocks | tokens | human minutes (estimated) A · B · C |
|---|---|---|---|---|---|---|---|---|
| original | 8/8 | 0/4 | 0/0 | 0/7 | 10/10 | 0/4 | 0 | 0.0 · 0.0 · 0.0 |
| a_only | 0/8 | 0/5 | 0/0 | 7/7 | 0/11 | 5/5 | 0 | 1.0 · 0.0 · 0.0 |
| general_v1 | 0/8 | 0/5 | 0/0 | 0/7 | 8/11 | 0/4 | 0 | 0.0 · 0.0 · 0.0 |
| general_v2 | 0/8 | 0/5 | 0/0 | 0/7 | 0/11 | 0/5 | 0 | 0.0 · 0.0 · 0.0 |

Independent verifier (`harness rsi reverify`, frozen round-2 holdout, min_gain 4.0):

- v2: **accept** (fold fold-a, base 2.0 → candidate 6.0, delta +4.0, flips 0, 24 evidence ids)
- sample-tuned v2 (passes C's frozen cases 13/13): **reject** (base 2.0 → candidate 3.0, delta +1.0)

Decision (`rsi012-round2-v2-before-wider-transfer`): **v2_verified_for_wider_trial** — v2 may be proposed for a wider transfer trial; sharing it still needs the pool owner's approval (round 1's share gate). Nothing is exported in round 2.
