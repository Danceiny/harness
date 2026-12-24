# IDV verifier area (V01–V06)

Verifier-side files for the independent delivery verification pilot (`experiments/idv/`).
Everything here is the independent verifier's side: the frozen contract and its sign-off,
the 12 holdout cases and their answer key, the simulated read-only probe, the blind runner,
the human-readable delivery report and the recorded results. The executor side is the top
level of `experiments/idv/`: `pilot.py` (`evaluate`, `recheck_only`), `contract.json`,
`fixture.py` and `samples/`.

The executor is handed a claim, a contract, pins and a manifest — never this directory.
`blind.py` proves it on every run: each round runs `evaluate` in a fresh temporary directory
that holds only `pilot.py`, `contract.json`, `fixture.py` and a thin driver, with no
`verifier/`, no cases and no answer key.

## What is here

| Path | What it is |
|---|---|
| `freeze.py`, `frozen-contract.json` | V01: the frozen contract record (version, `sha256(contract.json)`, signer role, fixed `frozen_at`, reason, pinned criteria) and its `check` |
| `holdout/cases.json` | V02: 12 synthetic holdout cases (3 valid, 3 errors, 6 insufficient) built from the fixture payloads and the simulated probe |
| `holdout/answer-key.json` | V02: expected `{result, recheck, failing_checks, checks, reasons}` per case; read only by `blind.py` |
| `probe.py` | V02: simulated independent read-only probe (reads `runtime.json` / synthetic payload table, derives the browser quote) |
| `tests/test_verifier.py` | V01–V05 tests (32) |
| `report.py` | V05: Chinese human summary (`条件 / 期望 / 独立观察 / 判定与动作`, overall verdict, minimal recheck scope, who handles it) plus the paired JSON |
| `blind.py`, `blind.sh` | V05: two-round offline blind test and the repair scenario |
| `handoff_run.py`, `tests/test_handoff.py` | V06: six handoff scenarios between two isolated directories (`../handoff.py` does the export, import and replay), and 12 tests |
| `results/handoff.json` | V06: the recorded scenarios, failures and refusals included |
| `results/` | V05: `blind-round1.json`, `blind-round2.json`, `blind-summary.json`, `repair.json` |

## How to run

Run from `experiments/idv/` with Python 3.9+ (standard library only) and Git:

```sh
python3 -B verifier/freeze.py check
sh verifier/blind.sh
python3 -B verifier/tests/test_verifier.py
python3 -B verifier/handoff_run.py
python3 -B verifier/tests/test_handoff.py
python3 -B -m unittest -v test_pilot
```

`freeze.py`:

- `freeze` writes `frozen-contract.json` and refuses to overwrite an existing freeze.
- `--amend --reason ... --version vN+1` writes a new version and keeps the old record as
  `frozen-contract.<old version>.json`; a changed contract is a new version, never an edit.
- `check` fails when `contract.json` no longer matches the frozen digest or the frozen record
  was modified. The executor cannot override the contract: `evaluate` pins the contract digest
  from the frozen record, so a modified contract yields `insufficient` with `reason: binding`.

`blind.sh` runs freeze check → 12 cases in round 1 → 12 cases in round 2 (each round a fresh
isolated executor process, nothing carried over) → repair scenario → summary, and prints
`idv-blind-ok cases=12 rounds=2 hits=24/24` as its last line. Any miss, any round disagreement
or a failed repair exits non-zero (`idv-blind-failed ...`).

## What is simulated, and what is not proven

- **Simulated:** the probe (no network, no headless browser; `probe.py` reads a runtime map
  and derives the quote from the two fixture payloads); the clock (fixed simulated seconds);
  the signer identity (`simulated-independent-verifier`, role `independent verifier`); the
  pins (computed in process from the frozen contract and the manifest). The holdout cases
  use deterministic synthetic revision SHAs from `fixture.revision()`; `fixture.sample()`
  still commits two real temporary git repositories to show target checks passing for real.
- **Isolation is within one repository, not a real separation of trust.** The verifier and
  executor sides live in the same checkout; `blind.py` proves the executor does not read
  verifier files at evaluation time (fresh directory without `verifier/`, fresh process),
  not that a real executor could not inspect the repository. True independence needs the
  verifier outside the repository, which this pilot does not do.
- **The 12/12 × 2 rounds are an offline synthetic blind test**, not a real independent
  acceptance sign-off. Public regression (4 tests in `test_pilot.py`) is reported separately
  and never counts as blind.
- **V06 used one kind of executor.** Both ends of the handoff are fresh Python processes in
  temporary directories on one machine. No agent tool was run, so every record says
  `cross_tool: unverified`.
- **Not done:** real probes and reviewers, a handoff between two real agent tools or two
  machines (rest of V06), and V07+: shadow observation, paired trials, review
  of false acceptance and human benefit.

## Remaining limits and failure samples

- The digests inside a handoff package detect damage only: whoever rewrites the package can
  recompute them. The refusal of a rewritten package rests on the pins the receiver holds
  separately, and here one script passes both. Nothing is signed, and executor ids are
  self-declared, so one end using two names would not be noticed.
- Export refuses unknown fields in the claim, its observations and the manifest. It does not
  judge the text inside known fields, or extra keys inside `versions` and `targets`.
- `results/handoff.json` keeps the V06 failure samples: a changed API revision, a tampered and
  a swapped package, an unreachable probe and a missing second executor.
- `evaluate` accepts both `idv.claim/v1` (second pin = `digest(targets)`) and
  `idv.claim/v2` (second pin = `digest(manifest)`); v1 has no manifest and is kept only for
  compatibility with the 4 public regression tests. New deliveries use v2.
- A modified contract under a self-declared pin is only refused when the caller passes the
  frozen pin; `evaluate` trusts the pins it is given. The verifier-side check (and
  `freeze.py check`) is what keeps the pin honest.
- Failure samples kept as history: the first report of `H04-wrong-api-revision` (API on the
  old revision, `recheck: [api, quote]`) is preserved in `results/repair.json` as
  `first_failure`, with `results/blind-summary.json` recording the same failure across rounds.
- `H06-incompatible-pair` is detected from the quote's observed `versions` not matching the
  pinned targets (`reason: incompatible`, `result: fail`), not by executing the two repos
  together. A real probe would have to compare the deployed pair the same way.
