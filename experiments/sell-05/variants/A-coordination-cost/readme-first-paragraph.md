# README first paragraph — Variant A (coordination cost)

> Parallel coding agents do more than spend tokens: every extra lane adds a coordination bill —
> waiting for a shared verification seat, rerunning after a neighbour's failure, and human minutes
> spent working out whose result belongs to whose commit. harness measures that bill and keeps each
> verification result bound to the commit that earned it. Calculate yours with **cost per qualified
> delivery = wait minutes × blocked lanes × loaded cost per minute + human minutes × loaded cost per
> minute** [H2], then run the timed trial to see the measurement a team starts from:
> `sh experiments/sell-05/try.sh` → last line `sell05-try-ok`.
>
> Measured on our own repository (fix `4c53dae`, merged in `d5cb9de`, released in harness 0.2.1; n=1): with the private-seat fix, two concurrent golden replays finish in 214.09 s wall clock against a 193.37 s serial control, with 0.0 minutes of seat or lock wait, 0 reruns and 0 mixed results [C1] [C2]. Before the fix, replays shared seats and corrupted each other [C4]. The gate's own runtime is untouched: in one passive observation before the fix, unit tests were 1267.42 s of a 1447.92 s `make verify` [C3]; seat isolation removes corruption and waiting for seats, not the gate's own runtime [C6].
>
> For tech leads who run 2–4 coding agents in parallel worktrees on one repository.

---

Claim bindings (measured on the harness 0.2.0 development tree; the fix from `4c53dae`, merged in `d5cb9de`, shipped in release 0.2.1, see `CHANGELOG.md`):

- [C1] measured, `4c53dae`, `E-20261221-9649e7` / `E-20261221-ae4c2a` / `E-20261221-dc5480`, n=1, golden corpus only (`experiments/rsi-006/results/metrics.json`).
- [C2] measured, same run, `E-20261221-9649e7` / `E-20261221-dc5480` / `E-20261221-ae4c2a`.
- [C3] measured (one passive observation, not controlled), `5bd0270`, `E-20261221-2b0acd`, n=1.
- [C4] measured (deterministic reproduction), pre-fix `b3858d1`, `experiments/rsi-006/results/results.jsonl` mode `old-seat-repro`.
- [C6] measured, `5bd0270` (`E-20261221-2b0acd`) and `4c53dae` (`experiments/rsi-006/README.md`).
- [H2] hypothesis; falsifier: readers compute it and still add agents without changing scheduling or tooling, or no team can supply its own wait and human minutes.
