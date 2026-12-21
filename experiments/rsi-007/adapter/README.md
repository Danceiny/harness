# RSI-007 Gear adapter

An external-process adapter that runs one work method (the `testing` playbook,
`rust/data/playbooks/testing.md`) through **Gear 0.2.5's ACE algorithm** and hands the result to
harness as an `harness.rsi.candidate/v0` manifest that `harness rsi check` validates. Nothing is
added to the Rust binary: Gear is a Python package imported by these scripts only, and the only
thing harness receives is a candidate directory (`manifest.json`, `playbook.md`,
`candidate.diff`).

## Files

| File | Role |
|---|---|
| `install_gear.sh` | clones Gear at tag `v0.2.5`, checks the commit and the sha256 of `ace.py` / `playbook.py`, prints `PYTHONPATH=…` (pure Python, no pip dependency for ACE) |
| `gear_ace_adapter.py` | the Gear ACE adapter: drives the real `gear.algorithms.ace.ACE` state machine (`--mode real` / `--mode fixture` / `--mode fallback`); `--mode fixture` without an importable Gear runs the builtin pure-stdlib ACE-shaped stand-in and labels it `engine: "builtin-fixture"` |
| `direct_proposal.py` | the direct-proposal arm: one reflection call with Gear's own ACE proposer prompt and schema, one evaluation |
| `task_runner.py` | runs one task attempt (headless `claude -p` on a replay seed's start tree, offline cargo build) and grades it with the hidden acceptance |
| `evals.py` | one playbook evaluation = one attempt per batch task, each graded through `harness prove` in a scratch `HARNESS_HOME` |
| `fixture_grade.py` | the offline fixture's toy checks (SIMULATED — phrase checks over the playbook text) |
| `compare.py` | writes `comparison.json` / `comparison.md` (pass rate, failure rate, search overhead, cost, tokens, wall, human interventions) |
| `collect_results.py` | copies a run's reports/candidates/evidence metadata into `results/` and replaces machine paths with placeholders |
| `test_adapter.py` | offline tests (`rust/tests/rsi007.rs` runs it with the built harness binary) |

## Pinned Gear version

| Item | Value |
|---|---|
| Package | `rsi-gear` 0.2.5 (npm tarball sha256 `62d61461d55fb6ce88fddf78856f087d6e7b27092dbc0deaa6a956c7fef63efc`) |
| Git tag / commit | `v0.2.5` / `cb89ebaf8602b613682d41e501d3e549246b8e1c` |
| `gear/algorithms/ace.py` sha256 | `fd788dc2af7119de20cc23ab4a0b338ba6e612644c1ae5b2a4ba843a090dbae6` |
| `gear/memory/playbook.py` sha256 | `ef3e543008b4dc03346ab8bc7f79fe2622240d9d9dafb03eb05e65f1f2a68d0f` |

`install_gear.sh` needs network once. The adapter refuses to run against a Gear tree whose
pinned files differ (`--gear-python-root`).

## Install and check

```sh
sh experiments/rsi-007/adapter/install_gear.sh /tmp/rsi007-gear-pin
export PYTHONPATH=/tmp/rsi007-gear-pin/gear/python
python3 -c "import gear; from gear.algorithms.ace import ACE; print(gear.__version__)"
```

## Run

```sh
# offline fixture (SIMULATED, no network, no model call, no cargo build; Gear optional)
sh experiments/rsi-007/fixture/run_fixture.sh experiments/rsi-007/results/fixture
# same fixture forced onto the no-Gear path (the CI runner's condition)
RSI007_NO_GEAR=1 sh experiments/rsi-007/fixture/run_fixture.sh /tmp/rsi007-fixture-nogear

# real comparison (costs model money; ~30-35 min)
sh experiments/rsi-007/run_real.sh /tmp/rsi007-real
```

Single steps (`--harness` is a built `target/debug/harness`):

```sh
# baseline evaluation only
PYTHONPATH=/tmp/rsi007-gear-pin/gear/python python3 experiments/rsi-007/adapter/gear_ace_adapter.py \
  --mode real --baseline-only --out /tmp/rsi007-real/baseline \
  --harness target/debug/harness --harness-home /tmp/rsi007-real/shared/harness \
  --user-home /tmp/rsi007-real/shared/user --repo . --batch experiments/rsi-007/batch.json

# direct proposal (needs the baseline report)
PYTHONPATH=/tmp/rsi007-gear-pin/gear/python python3 experiments/rsi-007/adapter/direct_proposal.py \
  --out /tmp/rsi007-real/direct --harness target/debug/harness \
  --harness-home /tmp/rsi007-real/shared/harness --user-home /tmp/rsi007-real/shared/user \
  --baseline-report /tmp/rsi007-real/baseline/report.json --eval-mode real

# Gear ACE, 2 rounds, reusing the shared baseline
PYTHONPATH=/tmp/rsi007-gear-pin/gear/python python3 experiments/rsi-007/adapter/gear_ace_adapter.py \
  --mode real --out /tmp/rsi007-real/ace --harness target/debug/harness \
  --harness-home /tmp/rsi007-real/shared/harness --user-home /tmp/rsi007-real/shared/user \
  --baseline-report /tmp/rsi007-real/baseline/report.json --rounds 2 --gear-python-root /tmp/rsi007-gear-pin/gear/python

# comparison table
python3 experiments/rsi-007/adapter/compare.py --baseline-report /tmp/rsi007-real/baseline/report.json \
  --direct-report /tmp/rsi007-real/direct/report.json --ace-report /tmp/rsi007-real/ace/report.json \
  --out /tmp/rsi007-real

# validate a produced candidate with harness (needs the scratch home that holds its evidence)
HARNESS_HOME=/tmp/rsi007-real/shared/harness harness rsi check /tmp/rsi007-real/ace/candidate
```

## How the Gear ACE state machine is driven

`gear_ace_adapter.py` imports the real `gear.algorithms.ace.ACE` class and calls `ACE.step(view,
state)` in a loop. Every effect Gear's ACE emits is executed by the adapter:

| Gear effect | What the adapter does |
|---|---|
| `execute` (baseline / candidate) | evaluates the playbook text on the 3-task batch: one headless `claude -p` task attempt per task in an isolated copy of the seed's start tree, then `cargo build --offline --locked --bin harness` and the hidden `accept.sh`, graded through `harness prove`; returns a Gear `EvidenceSet` (failed tasks stay in the denominator as `task_failed` with score 0) |
| `read` | returns the current candidate's playbook text as a Gear `ReadArtifact` page (base64 + sha256) |
| `meta` | calls the model once with Gear's own ACE reflector prompt and schema (`add`/`replace`/`remove`), returns the delta |
| `candidate` | takes the playbook text Gear's `MergePlaybook` rendered in the edit plan, registers the new candidate, returns its ref |

Gear's own code decides everything that makes it ACE: the reflection prompt, the playbook delta
merge (`MergePlaybook`, stable `entry_…` IDs), the `## Learned playbook` rendering, the
candidate comparison (`CompareCandidates` on mean per-task score) and the accept-only-if-better
rule that ends in `nominate` or `stop`.

### Outcomes

- `improved`: ACE nominated a candidate that scored strictly higher than the baseline; its
  manifest cites the baseline failures as `bad_evidence` and the candidate passes as
  `good_evidence`.
- `no-improvement`: ACE ran its rounds, every candidate scored at most the baseline, ACE
  nominated the anchor; the manifest keeps the shipped playbook unchanged and cites baseline
  failures/passes as evidence.
- fallback (`--mode fallback`, Gear not importable, a meta call failing, or an ACE loop
  exception): keeps the baseline playbook, cites `external:rsi-007/gear-failed/<run>` and still
  emits a manifest `harness rsi check` accepts.

### `task_runner.py` isolation

Each attempt exports the seed's start tree with `git archive` (no history), runs `claude -p
--bare` with a private `HOME`, `HARNESS_HOME`, `CARGO_HOME` and a private copy of the warm cargo
target directory, then builds offline and keeps the binary. The real `~/.harness` and `~/.cargo`
are never written; the only read of `~/.cargo` is copying the registry cache. The hidden
acceptance script is never shown to the task agent, the proposer or the curator: they see task
cards, pass/fail and the task agent's own last words.
