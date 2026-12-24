# Every parallel agent adds a coordination bill. Measure it before you pay it.

**For tech leads who run 2–4 coding agents in parallel worktrees on one repository.**

Parallel agents do more than spend tokens. They queue at the same verification gate, rerun
after a neighbour's failure, and make a person work out whose result belongs to whose commit.
That queue is the coordination bill — and you can calculate it before adding another agent:

**cost per qualified delivery = wait minutes × blocked lanes × loaded cost per minute + human minutes × loaded cost per minute**

**Try it — one timed action (15.65 s warm / 29.02 s cold on our 14-core macOS machine [C7]):**

```sh
sh experiments/sell-05/try.sh
```

Expected: the last line is `sell05-try-ok`.

With the private-seat fix (released in harness 0.2.1; first commit `4c53dae`, merged in `d5cb9de`), two concurrent golden replays finish in 214.09 s wall clock against a 193.37 s serial control, with 0.0 minutes of seat or lock wait, 0 reruns and 0 mixed results [C1] [C2]. Before the fix (`b3858d1`), both replays shared fixed seats under `/tmp/harness-golden/<case>`: one replay read the other's file and both seats vanished [C4].

What the fix does not change: the gate's own runtime. In one passive observation (harness 0.2.0 at `5bd0270`), a full `make verify` took 1447.92 s (24 min 08 s): 1267.42 s unit tests and 154.95 s golden replay; a third lane waited 689 s (11 min 29 s) on an external lock [C3]. Seat isolation removes corruption and waiting for seats, not the gate's own runtime [C6].

**Worked example (arithmetic only, not a measurement):** 11.5 min × 1 blocked lane × $1/min = $11.50 per delivery [EX1]. Plug in your own loaded cost and your own lane count.

**Hypothesis (not yet a claim):** for a small team running 2–4 coding agents, seat isolation can remove most of the waiting and hand-off minutes per qualified delivery without lowering acceptance [H1]. Falsifier: a timed trial with real users where lanes still wait on shared seats, results get mixed, or human minutes per delivery do not fall. **Hypothesis (not yet a claim):** a team can price its coordination bill with cost per qualified delivery = wait minutes × blocked lanes × loaded cost per minute + human minutes × loaded cost per minute [H2]. Falsifier: readers compute it and still add agents without changing scheduling or tooling, or no team can supply its own wait and human minutes.

---

Claim bindings — every number above is bound to a version or commit and an evidence id (measured on the harness 0.2.0 development tree; the fix — first commit `4c53dae`, merged in `d5cb9de` — shipped in release 0.2.1, see `CHANGELOG.md`):

- [C1] measured, `4c53dae` (merged `d5cb9de`), `E-20261221-9649e7` (exit 0, 17 passed, 213.75 s) vs `E-20261221-ae4c2a` (serial control, exit 0, 17 passed, 195.92 s) and `E-20261221-dc5480` (deliberately failing lane, exit 101, 16 passed / 1 failed); n=1 per condition, one 14-core aarch64 macOS machine, golden corpus only (17 cases), wall 214.09 s concurrent vs 193.37 s serial; source `experiments/rsi-006/results/metrics.json`.
- [C2] measured, same run, `E-20261221-9649e7` / `E-20261221-dc5480` / `E-20261221-ae4c2a`; wait 0.0 min, reruns 0, mixed results 0 (`experiments/rsi-006/results/metrics.json` answers).
- [C3] measured, one passive observation (n=1, not controlled), `5bd0270`, `E-20261221-2b0acd`, exit 0; source `experiments/sell-03/results/observation.json`.
- [C4] measured (deterministic reproduction), pre-fix `b3858d1`; source `experiments/rsi-006/results/results.jsonl` mode `old-seat-repro` (`collision: true`, `vanished_under_a_replay: true`); no harness evidence id was minted for this mode (the RSI-006 runner appends JSON to results.jsonl without calling harness prove).
- [C6] measured, `5bd0270` (`E-20261221-2b0acd`) and `4c53dae` (golden corpus ~3.5 min; `experiments/rsi-006/README.md`); n=1.
- [C7] measured, `E-20261221-f3dbd3` (warm, 15.65 s) and `E-20261221-9ab3ac` (cold, 29.02 s), recorded head `4a9dc42` (dirty: uncommitted SELL-05 files during the run); n=1 each; source `experiments/sell-05/results/trial.json`.
- [EX1] example arithmetic only; the 11.5 min input is the observed 689 s lock wait in `E-20261221-2b0acd`.
- [H1] hypothesis; not a claim; falsifier stated above.
- [H2] hypothesis; not a claim; falsifier stated above.
