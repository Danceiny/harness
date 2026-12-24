# Changelog entry — Variant A (coordination cost)

Proposed entry for `CHANGELOG.md` under `Unreleased → Added`:

### Added

- **A timed trial for the coordination cost of parallel agents.** Parallel coding agents queue at
  one verification gate. The private-seat fix (first commit `4c53dae`, merged in `d5cb9de`, released
  in harness 0.2.1) stops two concurrent golden replays from
  deleting each other's seats: two concurrent golden replays finish in 214.09 s wall clock against a 193.37 s serial control, with 0.0 minutes of seat or lock wait, 0 reruns and 0 mixed results [C1] [C2].
  `sh experiments/sell-05/try.sh` runs the timed trial and prints `sell05-try-ok`; it needs a
  checkout at `d5cb9de` or later and a Rust toolchain. What it does not change: in one passive
  observation before the fix, a full `make verify` took 1447.92 s (24 min 08 s): 1267.42 s unit tests and 154.95 s golden replay; a third lane waited 689 s (11 min 29 s) on an external lock [C3] —
  Seat isolation removes corruption and waiting for seats, not the gate's own runtime [C6].

---

Claim bindings (measured on the harness 0.2.0 development tree; the fix shipped in release 0.2.1, see `CHANGELOG.md`):

- [C1] measured, `4c53dae`, `E-20261221-9649e7` / `E-20261221-ae4c2a` / `E-20261221-dc5480`, n=1, single 14-core macOS machine, golden corpus only.
- [C2] measured, same run.
- [C3] measured (one passive observation, not controlled), `5bd0270`, `E-20261221-2b0acd`, n=1.
- [C6] measured, `5bd0270` (`E-20261221-2b0acd`) and `4c53dae`.
