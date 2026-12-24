# Before you add another agent: find out where the verification wait actually is.

**For tech leads who run 2–4 coding agents in parallel worktrees on one repository.**

Two agents finish; both start the gate; one sits there. Is it the shared seat, an external lock,
or the gate itself? Guessing wrong buys you the wrong fix. Run one timed trial and look at the
minutes it prints:

```sh
sh experiments/sell-05/try.sh
```

Expected: the last line is `sell05-try-ok` (15.65 s warm / 29.02 s cold on our 14-core macOS machine [C7]).

What it shows, with the private-seat fix (released in harness 0.2.1; first commit `4c53dae`, merged in `d5cb9de`):

- **Seats: 0.0 minutes of wait.** Two concurrent golden replays finish in 214.09 s wall clock
  against a 193.37 s serial control, 0 reruns, 0 mixed results; a lane killed with SIGKILL
  does not stop the other, which still finishes exit 0 [C1] [C2] [C5].
- **Before the fix (`b3858d1`), the shared seat did not make lanes wait — it corrupted them.**
  One replay read the other's file and both seats vanished [C4].
- **The wait you can locate is mostly the gate's own runtime.** In one passive observation
  (harness 0.2.0 at `5bd0270`), a full `make verify` took 1447.92 s (24 min 08 s): 1267.42 s unit
  tests and 154.95 s golden replay; a third lane waited 689 s (11 min 29 s) on an external lock
  [C3]. Seat isolation removes corruption and waiting for seats, not the gate's own runtime [C6].

**Hypothesis (not yet a claim):** a team that locates its wait before choosing a fix saves more
wall-clock per delivery than one that adds seat isolation first [H-B]. Falsifier: teams that
locate their wait still spend the next cycle on shared-seat isolation while their measured wait
was gate runtime or lock queue. **Hypothesis (not yet a claim):** the three places a verification
wait can hide are the shared seat, an external lock, and the gate's own runtime [H-B2].
Falsifier: a team finds its waiting minutes in a fourth place the trial does not measure.

---

Claim bindings — every number above is bound to a version or commit and an evidence id (measured on the harness 0.2.0 development tree; the fix — first commit `4c53dae`, merged in `d5cb9de` — shipped in release 0.2.1, see `CHANGELOG.md`):

- [C1] measured, `4c53dae` (merged `d5cb9de`), `E-20261221-9649e7` (exit 0, 17 passed, 213.75 s) vs `E-20261221-ae4c2a` (serial control, exit 0, 17 passed, 195.92 s) and `E-20261221-dc5480` (deliberately failing lane, exit 101, 16 passed / 1 failed); n=1 per condition, one 14-core aarch64 macOS machine, golden corpus only (17 cases), wall 214.09 s concurrent vs 193.37 s serial; source `experiments/rsi-006/results/metrics.json`.
- [C2] measured, same run, `E-20261221-9649e7` / `E-20261221-dc5480` / `E-20261221-ae4c2a`; wait 0.0 min, reruns 0, mixed results 0.
- [C3] measured, one passive observation (n=1, not controlled), `5bd0270`, `E-20261221-2b0acd`, exit 0; source `experiments/sell-03/results/observation.json`.
- [C4] measured (deterministic reproduction), pre-fix `b3858d1`; source `experiments/rsi-006/results/results.jsonl` mode `old-seat-repro` (`collision: true`, `vanished_under_a_replay: true`); no harness evidence id was minted for this mode (the RSI-006 runner appends JSON to results.jsonl without calling harness prove).
- [C5] measured (qualitative: no duration cited), full `make verify` interrupt at `8eee4dc` (contains the fix): lane A killed with SIGKILL in its golden phase, survivor `E-20261221-8d4417` exit 0, stale seat roots swept by the next replay; source `experiments/rsi-006/results/full-gate-metrics.json` (`other_experiments`, mode `interrupt`). Bound to that id on 2026-12-24; before, C5 cited the golden-only reproduction `experiments/rsi-006/results/results.jsonl` mode `interrupt`, for which no evidence id was minted.
- [C6] measured, `5bd0270` (`E-20261221-2b0acd`) and `4c53dae` (golden corpus ~3.5 min; `experiments/rsi-006/README.md`); n=1.
- [C7] measured, `E-20261221-f3dbd3` (warm, 15.65 s) and `E-20261221-9ab3ac` (cold, 29.02 s), recorded head `4a9dc42` (dirty: uncommitted SELL-05 files during the run); n=1 each; source `experiments/sell-05/results/trial.json`.
- [H-B] hypothesis; not a claim; falsifier stated above.
- [H-B2] hypothesis; not a claim; falsifier stated above.
