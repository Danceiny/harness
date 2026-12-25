# Changelog entry — Variant B (locate the wait)

Proposed entry for `CHANGELOG.md` under `Unreleased → Added`:

### Added

- **A timed trial that locates the verification wait of parallel agents.** With two agents in
  parallel worktrees running one gate, the waiting minutes can hide in the shared seat, an external
  lock, or the gate's own runtime. `sh experiments/sell-05/try.sh` runs the timed trial and prints
  `sell05-try-ok`; it needs a checkout at `d5cb9de` or later and a Rust toolchain. With the
  private-seat fix (first commit `4c53dae`, merged in `d5cb9de`, released in harness 0.2.1) seats wait 0.0 minutes: two concurrent golden replays finish in 214.09 s
  wall clock against a 193.37 s serial control, 0 reruns, 0 mixed results [C1] [C2], and a lane
  killed with SIGKILL does not stop the other, which still finishes exit 0 [C5]. Before the fix (`b3858d1`), the
  shared seat corrupted replays instead of making them wait [C4]. What remains is mostly the gate's
  own runtime: in one passive observation (harness 0.2.0 at `5bd0270`), a full `make verify` took
  1447.92 s (24 min 08 s): 1267.42 s unit tests and 154.95 s golden replay; a third lane waited 689 s (11 min 29 s) on an external lock [C3] — seat isolation removes corruption and waiting for seats, not the gate's own runtime [C6].

---

Claim bindings (measured on the harness 0.2.0 development tree; the fix shipped in release 0.2.1, see `CHANGELOG.md`):

- [C1] measured, `4c53dae`, `E-20261221-9649e7` / `E-20261221-ae4c2a` / `E-20261221-dc5480`, n=1, single 14-core macOS machine, golden corpus only.
- [C2] measured, same run.
- [C3] measured (one passive observation, not controlled), `5bd0270`, `E-20261221-2b0acd`, n=1.
- [C4] measured (deterministic reproduction), pre-fix `b3858d1`, `experiments/rsi-006/results/results.jsonl` mode `old-seat-repro` (no E-id minted by the RSI-006 runner).
- [C5] measured (qualitative: no duration cited), full `make verify` interrupt at `8eee4dc` (contains the fix): lane A killed with SIGKILL in its golden phase, survivor `E-20261221-8d4417` exit 0, stale seat roots swept by the next replay; source `experiments/rsi-006/results/full-gate-metrics.json` (`other_experiments`, mode `interrupt`). Bound to that id on 2026-12-24; before, C5 cited the golden-only reproduction `experiments/rsi-006/results/results.jsonl` mode `interrupt`, for which no evidence id was minted.
- [C6] measured, `5bd0270` (`E-20261221-2b0acd`) and `4c53dae`.
