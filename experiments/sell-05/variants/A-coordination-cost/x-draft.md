# X draft — Variant A (coordination cost)

Character count is checked by `check_materials.py` against the 280-character limit (text between
the fences only).

```text
Every parallel agent adds a coordination bill. Measure yours: sh experiments/sell-05/try.sh → sell05-try-ok (harness 0.2.1+, fix 4c53dae). Two concurrent replays: 214.09 s vs 193.37 s serial, 0 mixed results (n=1) [C1] [C2].
```

Claim bindings: [C1] `4c53dae`, `E-20261221-9649e7` vs `E-20261221-ae4c2a`, n=1; [C2] `E-20261221-9649e7` / `E-20261221-dc5480` / `E-20261221-ae4c2a`. Measured on the 0.2.0 development tree; the fix (merged `d5cb9de`) shipped in release 0.2.1 (`CHANGELOG.md`).
