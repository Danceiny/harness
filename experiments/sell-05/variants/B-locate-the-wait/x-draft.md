# X draft — Variant B (locate the wait)

Character count is checked by `check_materials.py` against the 280-character limit (text between
the fences only).

```text
Where is your verification wait? Shared seat, external lock, or gate runtime? Run sh experiments/sell-05/try.sh → sell05-try-ok (harness 0.2.1+, fix 4c53dae). Seats: 0.0 min wait, 0 mixed results; gate runtime unchanged (n=1) [C1] [C2] [C6].
```

Claim bindings: [C1] `4c53dae`, `E-20261221-9649e7` vs `E-20261221-ae4c2a`, n=1; [C2] `E-20261221-9649e7` / `E-20261221-dc5480` / `E-20261221-ae4c2a`; [C6] `5bd0270` (`E-20261221-2b0acd`) and `4c53dae`. Measured on the 0.2.0 development tree; the fix (merged `d5cb9de`) shipped in release 0.2.1 (`CHANGELOG.md`).
