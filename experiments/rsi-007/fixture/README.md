# RSI-007 offline fixture (SIMULATED)

This directory is the offline, no-network, no-model fallback for the Gear ACE adapter. It
exists so the adapter can be exercised end to end on any machine with a built `harness` binary
and `python3` — **Gear is optional**: when the pinned Gear 0.2.5 package is importable (see
`../adapter/install_gear.sh`) the fixture drives the real `gear.algorithms.ace.ACE` state
machine (`engine: "gear-0.2.5"`); without Gear it runs a builtin pure-stdlib ACE-shaped
stand-in — same steps, scripted curator — and labels the run `engine: "builtin-fixture"`.
`RSI007_NO_GEAR=1` forces the no-Gear path (the CI runner's condition). The failure-degradation
path can be tested deterministically too.

**What it is not.** The three "tasks" (`rsi-149ef6c5`, `rsi-23e3844a`, `rsi-41d866fd` — the
same ids as the real batch) are toy checks over the playbook text: `adapter/fixture_grade.py`
exits 0 when the text contains a phrase (`minimal edit`, `narrow test`, `two-sentence summary`).
There is no task agent, no model call, no build. Every fixture output is marked
`"simulated": true`, and the comparison table says `SIMULATED (fixture)` in its title. It proves
the wiring — Gear ACE state machine → propose → evaluate → reflect → update playbook → candidate
manifest → `harness rsi check` — and nothing about task success.

## What the fixture runs

| Step | Command (in `run_fixture.sh`) | What it does |
|---|---|---|
| baseline | `gear_ace_adapter.py --mode fixture --baseline-only` | grades the shipped `testing` playbook text on the 3 toy checks through `harness prove` (0/3) |
| direct proposal | `direct_proposal.py --eval-mode fixture --fixture-delta fixture/direct-delta.json` | applies one scripted delta (2 entries) with Gear's `MergePlaybook` (or the builtin merge without Gear), evaluates it (2/3), emits a candidate manifest |
| ACE | `gear_ace_adapter.py --mode fixture` | runs the real `gear.algorithms.ace.ACE` state machine (or the builtin ACE-shaped loop without Gear) for 2 rounds with a scripted curator (no model), evaluates each candidate, emits the nominated candidate manifest (2/3) |
| compare | `compare.py --simulated` | writes `comparison.json` / `comparison.md` with the `SIMULATED` label |

Both arms end at 2/3 on the toy checks: the fixture deliberately makes the direct proposal and
the two-round ACE loop reach the same toy score so the comparison can show the search overhead
(one meta call vs two candidate evaluations) without any claim of improvement.

## Failure-degradation path

`adapter/gear_ace_adapter.py --mode fallback` (or running with Gear not importable, or an ACE
loop that raises or nominates the anchor) writes a candidate whose playbook is the unchanged
baseline, cites `external:rsi-007/gear-failed/<run>` as bad evidence, and still passes
`harness rsi check`. `rust/tests/rsi007.rs` runs that path against the real binary.
