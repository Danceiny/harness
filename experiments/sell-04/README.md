# SELL-04 · Opportunity pack: customer problem → engineering task → evidence

Issue [#35](https://github.com/Danceiny/harness/issues/35) (roadmap #14). A reusable Seller workflow sample that runs offline in this repository: one `opportunity_id` links the audience, problem source, hypothesis, owner, budget, experiment, tasks, evidence, trial result and decision. Channel logic (publishing, contacting customers, telemetry) stays out of the Rust core and out of this pack.

**Conclusion.** The chain #9 → #18 → demo draft → simulated trial → next task replays in a scratch `HARNESS_HOME` with the existing harness commands (`task`, `checkpoint`, `handoff --check`, `prove`, `ask`, `dod`, `done`), the record validates (`ok=true`, `stage=ready`) with the four #18 metrics recorded from #18's full `make verify` measurement, each backed by recorded evidence ids (until 2026-12-24 they were `pending` placeholders, `value: null`, note `待 #18 实测`, rather than fabricated results; see [the measurement section](#measurement-18)), a second run resumes from the checked handoff and creates no duplicate task or evidence, and the refusal rules hold (27/27 tests). No product code changed; the format, validator and sample are plain files under `experiments/sell-04/`.

## What is here

| Path | What it is |
|---|---|
| `opportunity.json` | The worked example: the validated `harness.sell.opportunity/v1` record for `opp-20261221-parallel-verify-wait` |
| `validate_opportunity.py` | Minimal stdlib-only validator: required fields and the workflow rules (exit 0 valid, 1 refused, 2 unreadable) |
| `test_validator.py` | Tests: every refusal path of the validator and the replay (interrupt, resume, no duplicates) |
| `replay_sell04.sh` | The replay: measure → demo draft → owner authorization ask → simulated trial → next task; idempotent and resumable |
| `measure_parallel_verify.sh` | A synthetic model of the pre-fix fixed seat (#9): two scripted seat-lock workers vs a serial control, results isolated per commit. It never runs harness, so the contention is reproduced by construction; the real #18 measurement is [`experiments/rsi-006/results/full-gate-metrics.json`](../rsi-006/results/full-gate-metrics.json) |
| `check_demo_draft.sh` | Checks a demo draft has start, expected output, failure handling, rollback, an evidence id and the simulated marker |
| `demo_try.sh` | The one reproducible Try action the demo points at (offline, prints `sell04-demo-ok`) |
| `trial_simulate.sh` | Offline simulated trial: three scripted reviewers run the demo's Try action; simulated only, `real_users=0` |
| `check_pack_binding.sh` | Checks the seller-workflow pack is pinned in `.harness/project.toml` and named in `harness brief` |
| `pack/` | The org pack as plain files: `manifest.toml`, `domains/custom/seller-workflow/` (`pack.md`, `bindings/`, `results/`) |
| `templates/` | Templates the replay fills: opportunity record, demo draft, trial result |
| `results/` | The worked example's recorded evidence metadata, opportunity record, trial result, summary and replay result |

## The versioned format (`harness.sell.opportunity/v1`)

One JSON record per opportunity; every field is described in
[`pack/domains/custom/seller-workflow/bindings/opportunity-schema.md`](pack/domains/custom/seller-workflow/bindings/opportunity-schema.md).
The same `opportunity_id` (here `opp-20261221-parallel-verify-wait`, the id of the #34 problem card `experiments/sell-03/problem-card.json` and the #18 measurement data) is on the record, the trial result, the summary and the task goals.

| Link | Field | Worked example |
|---|---|---|
| Audience | `audience.{segment,users,budget_decider}` | teams running several coding agents in parallel worktrees |
| Problem source | `problem.source[]` (`type`, `ref`) | `issue` Danceiny/harness#9 and #18 |
| Hypothesis | `hypothesis.{statement,falsifier,measure}` | one shared seat lock makes wait visible and keeps results per commit |
| Owner | `owner.{accountable,role}` | harness creator worker (`rsi/35-opportunity-pack`) |
| Budget | `budget.{unit,amount,spent}` | 1 worker session, spent 1 |
| Experiment | `experiment.{id,script,evidence_ids}` | `SELL-04`, `measure_parallel_verify.sh` |
| Tasks | `tasks[]` (`step`, `title`, `task_id`, `state`) | measure, demo-draft, run-simulated-trial, package-seller-workflow-pack |
| Evidence | `evidence[]` (`id` E-…, `kind`, `status`, `claim`) | measurement, demo, trial_simulated |
| Trial result | `trial.{mode,status,reviewers,result,evidence_ids}` | simulated, completed, 3 scripted reviewers, pass |
| Validations | `validations.{technical,user,paid}` | technical passed; user not_started; paid not_started |
| Measurement | `measurement.requirements`, `measurement.metrics.*` | four #18 metrics (`wait_minutes` 0.001, `rerun_count` 0, `human_minutes` 0.0, `misused_result_count` 0) `recorded` with their evidence ids (until 2026-12-24: `pending` placeholders) |
| Decision | `decision.{status,note}` and `next_task` | continue → package seller-workflow org pack |

Evidence kinds: `measurement`, `demo`, `trial_simulated`, `trial_real`, `user_validation`, `payment`.
Statuses: evidence `recorded`/`planned`; authorization `not_requested`/`pending`/`granted`/`denied`; trial `not_started`/`completed`/`failed`; validation `not_started`/`passed`/`failed`/`not_applicable`; decision `pending`/`continue`/`change`/`stop`; measurement `pending`/`recorded`.

## Rules the validator enforces

| Rule | Refusal | Stage / outcome |
|---|---|---|
| Missing problem source (empty, or a source without a `ref`) | `problem.source` | `investigation` / `return_to_investigation` |
| Effect claim without recorded evidence (none, planned or unknown id) | `effect_without_evidence` | `evidence_required` / `blocked_effect_claim` |
| Passed validation without recorded evidence of the right kind | `validations.<step>.evidence` | `evidence_required` / `blocked_effect_claim` |
| Completed trial without recorded trial evidence | `trial_without_evidence` | `evidence_required` / `blocked_effect_claim` |
| Simulated trial cited as user validation | `simulated_trial_is_not_user_validation` | `evidence_required` / `blocked_effect_claim` |
| Authorization not `granted`, but a trial, market validation, effect claim or decision is recorded | `unauthorized_trial`, `unauthorized_validation`, `unauthorized_claim`, `unauthorized_decision` | `draft` / `refused_while_draft` |
| A valid record that is not authorized yet | — (exit 0) | `draft` / `awaiting_authorization` |
| External opportunity with a market step `not_applicable` | `external_cannot_skip_market` | `refused` |
| Internal refactor with user and paid `not_applicable` | allowed | `ready` / `advance` |
| Measurement `pending` metric with a value, or a note that does not say `待 #18 实测` | `measurement.<metric>.placeholder` | `refused` |
| Measurement `recorded` metric without a numeric value | `measurement.<metric>.value` | `evidence_required` / `blocked_effect_claim` |
| Measurement `recorded` metric without recorded evidence (none, planned or unknown id) | `measurement.<metric>.evidence` | `evidence_required` / `blocked_effect_claim` |
| Missing `measurement` section, `requirements`, or one of the four #18 metrics | `measurement.requirements`, `measurement.<metric>` | `refused` |
| Duplicate `task_id` in `tasks[]` | `duplicate_task` | `refused` |

The three ledgers are never merged: `technical` needs measurement/demo/trial evidence, `user` needs recorded `user_validation` or `trial_real` evidence (a simulated trial never counts), `paid` needs recorded `payment` evidence. `kind = "internal_refactor"` may skip the market steps (`user`, `paid` = `not_applicable`); `kind = "external"` may not.

## Measurement (#18)

The `measurement` block names the requirements from #34's
[`experiments/sell-03/measurement-requirements.md`](../sell-03/measurement-requirements.md) (M1–M4) and
carries the four metrics #18 must measure:

| Metric | #18 requirement | What a `recorded` value needs |
|---|---|---|
| `wait_minutes` | M1 wait minutes per qualified delivery, concurrent vs serial | numeric value + recorded evidence id |
| `rerun_count` | M2 reruns per delivery, with reason | numeric value + recorded evidence id |
| `human_minutes` | M3 human minutes per delivery | numeric value + recorded evidence id |
| `misused_result_count` | M4 misused verification results per experiment | numeric value + recorded evidence id |

When this pack was delivered (2026-12-21) the #18 full-`make verify` numbers were **not measured yet**, so
every metric was a `pending` placeholder: `value` was `null` (never `0` or a guess) and the note said
`待 #18 实测`. The record validated, because no claim is derived from a placeholder. The partial #18 data in
`experiments/rsi-006/results/metrics.json` is n=1 and golden-corpus-only, not the full gate measurement the
#34 requirements ask for, so it did not fill these metrics.

**Recorded on 2026-12-24** (main `ec499cd`, harness 0.2.8) from #18's full measurement,
[`experiments/rsi-006/results/full-gate-metrics.json`](../rsi-006/results/full-gate-metrics.json) (`harness.sell.verify-metrics/v1`, card `opp-20261221-parallel-verify-wait`; evidence metadata
copies in [`experiments/rsi-006/results/evidence-full/`](../rsi-006/results/evidence-full/)). The run: full
`make verify` at `8eee4dc` (it contains the process-private seats of `d5cb9de`), 3 repeats × 2 lanes = 6 qualified
deliveries per mode, on one **10-core** macOS arm64 machine (`machine.cores` in that file; the #18 comment says
14 cores). Each id is also in the record's `evidence[]` as `kind: measurement, status: recorded`.

| Metric | Recorded value | Note (serial control and caveats) | Evidence ids |
|---|---|---|---|
| `wait_minutes` | **0.001** (concurrent with private seats, mean and median, n=6) | serial control mean 5.061, median 4.893, range 0.001–10.30 (n=6); both lanes through the external machine lock 5.717 / 15.835 min (lock waits 342.93 s / 949.99 s, n=1) | concurrent `E-20261221-42d328`, `-7e4cdc`, `-722ca5`, `-b5bd0c`, `-89f5bc`, `-e14970`; serial `E-20261221-de3623`, `-d240a2`, `-c2d9a1`, `-e0af8b`, `-a064b9`, `-c74fdb`; locked `E-20261221-fa2358`, `-3c099b` |
| `rerun_count` | **0** | serial control 0, concurrent 0 (6/6 first-try passes each) | the 12 concurrent and serial ids |
| `human_minutes` | **0.0** | serial control 0.0; `human_events: []` — a scripted run, not a team's human time | the 12 concurrent and serial ids |
| `misused_result_count` | **0** | serial control 0; 0 across all 17 lane evidences | the 12, plus crosstalk `E-20261221-a325d6` / `-993e9e`, locked `-fa2358` / `-3c099b`, interrupt survivor `-8d4417` |

The validator holds one value per metric, so the serial control and the caveats live in each metric's
`note`. `measure_parallel_verify.sh` (`E-20261221-5e1ae5`) is a synthetic model of the pre-fix seat and fills
none of them. To record a metric, set `status: "recorded"`, a numeric `value` and `evidence_ids` naming
recorded evidence; the validator refuses a `pending` placeholder that carries a value or lacks the
`待 #18 实测` note, and refuses a `recorded` metric without a value or recorded evidence
(`evidence_required` / `blocked_effect_claim`). The tests build their own pending metric for the placeholder
rules, so those rules stay tested now that the worked example is recorded.

## Handoff check

The handoff a successor resumes from is checked, not assumed. After each `harness checkpoint` and
whenever a step resumes an already-closed task, `replay_sell04.sh` runs
`harness handoff --check -t <task>`: the step fails if the handoff is missing, has nothing recorded
since creation, or contains an absolute/machine-specific path or a broken relative link. The replay
then reads the handoff with `harness handoff -t <task>` and asserts it still names the opportunity
(`opportunity_id=…` in its goal). A resume therefore starts from a handoff that passed the check.

```sh
python3 experiments/sell-04/validate_opportunity.py experiments/sell-04/opportunity.json
```

## Reproduce

From the repository root. Everything runs in a scratch `HARNESS_HOME` and scratch repository; nothing touches the real `~/.harness`, no network, no publishing, no customer contact, no telemetry.

```sh
(cd rust && cargo build --locked --bin harness)     # or use an installed harness on PATH

# 1. The tests: 25 validator tests + the replay (interrupt, resume, no duplicates, handoff checks)
python3 experiments/sell-04/test_validator.py --bin target/debug/harness

# 2. The replay in a fresh scratch world (records evidence ids, writes the record)
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-replay

# 3. Run it again: it resumes from the handoff and the closed tasks, creating nothing new
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-replay

# 4. Interrupt after the demo draft, then resume from the handoff
SELL04_STOP_AFTER=demo sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-int
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-int

# 5. The synthetic seat model alone (concurrent seat-lock workers vs serial control; not a harness measurement)
sh experiments/sell-04/measure_parallel_verify.sh --seat-seconds 1

# 6. Validate the worked example record
python3 experiments/sell-04/validate_opportunity.py experiments/sell-04/opportunity.json
```

What a run does, step by step (all in the scratch repo, with the harness binary named by `--bin`):

1. `harness setup --name "Seller Demo" --role seller --id seller-demo`; `harness init --name "sell04-demo" --id sell04 --verify "sh experiments/sell-04/demo_try.sh"` writes the scratch project contract, then the pack binding is appended (`[packs] remote = "experiments/sell-04/pack"`, `[domains] ids = ["seller-workflow"]`).
2. **Measure** — task `Measure parallel verify contention`; `harness prove -- sh experiments/sell-04/measure_parallel_verify.sh --seat-seconds 1`; `harness checkpoint`; `harness handoff --check -t <task>`; `harness dod attest D1`; `harness done`.
3. **Demo draft** — task `Draft seller demo`; writes `demo/demo-draft.md`; `harness prove -- sh experiments/sell-04/check_demo_draft.sh demo/demo-draft.md`; `harness checkpoint`; `harness handoff --check -t <task>`; `harness dod attest D1 D2`; `harness done`.
4. **Simulated trial** — task `Run simulated trial`; `harness ask add` → `harness ask send` → `harness ask answer` (the owner's authorization, recorded offline); `harness checkpoint`; `harness handoff --check -t <task>`; `harness prove -- sh experiments/sell-04/trial_simulate.sh demo/demo-draft.md --reviewers 3`; `harness checkpoint`; `harness handoff --check -t <task>`; `harness dod attest D1 D2`; `harness done`.
5. **Next task** — task `Package seller-workflow org pack` (`harness task new … --layer module`), `harness task relate` to the demo and trial tasks, `harness checkpoint` with the next step (only if the handoff does not record it yet); `harness handoff --check -t <task>`; stays open.
6. `harness prove -- sh experiments/sell-04/check_pack_binding.sh`; builds the opportunity record from the task ids and evidence ids (the template carries the four #18 metrics as recorded, with their #18 evidence ids); validates it; writes the record, trial result and summary into the scratch repo's pack `results/` directory.

`--record DIR` copies the opportunity record, trial result, summary and evidence metadata there (the files under `results/` in this directory came from one such run; on 2026-12-24 `results/opportunity.json` got the same #18 measurement edit as `opportunity.json` and the template, so it is what a replay now writes with that run's ids). `--out FILE` writes the JSON replay result.

## Worked example: the chain #9 → #18 → demo draft → simulated trial → next task

Recorded in a scratch home (`HARNESS_HOME=/tmp/sell04-worked.CBx6uf/home`, scratch repo `/tmp/sell04-worked.CBx6uf/repo`) with the binary built from this branch; metadata copies are in `results/evidence/`, the record in `opportunity.json`, the replay result in `results/replay-result.json`.

| Step | Task id | Evidence id | Result |
|---|---|---|---|
| Pack binding (seller-workflow named in the brief) | `T-sell04-20261221-measure-parallel-verify-contenti` | `E-20261221-c8abab` | `pack_binding=ok pack=seller-workflow brief=yes` |
| Measure step: the synthetic model of the pre-fix seat (not #18's data) | `T-sell04-20261221-measure-parallel-verify-contenti` | `E-20261221-5e1ae5` | `contention_reproduced=yes serial_clean=yes results_isolated=yes` (4.43 s) |
| Demo draft | `T-sell04-20261221-draft-seller-demo` | `E-20261221-2c3273` | `demo_draft=valid sections=4 evidence_cited=yes simulated_marker=yes` |
| Simulated trial (owner ask `Q-20261221-0282ed` answered offline) | `T-sell04-20261221-run-simulated-trial` | `E-20261221-df6872` | `simulated_trial=pass reviewers=3 real_users=0` (0.87 s) |
| Next task | `T-sell04-20261221-package-seller-workflow-org-pack` | — (open, `layer=module`) | next: package the seller-workflow pack; user and paid validation not started |

At that run (2026-12-21) the record's `measurement.metrics` kept all four #18 metrics `pending` with `value: null` and a note `待 #18 实测`, because #18 had not produced the full-`make verify` numbers. Since 2026-12-24 the record and the template carry them recorded from #18 (see [Measurement (#18)](#measurement-18)); the ids in the table above are unchanged.

Evidence ids are SHA-bound to the scratch repo's commits and live in the scratch home, so the ids above are the ones from that recorded run; a fresh run prints its own ids. The evidence metadata copies keep the command, task, exit code, duration and commit.

Second run on the same scratch root: `task_created` 0, every step `resumed: task … already closed`, `handoff_check task=… ok` on each resumed step and after each checkpoint (`handoff --check` exit 0), `evidence_exists … (not recorded again)`, the next task's checkpoint is not appended twice, 4 tasks and 5 evidence rows in total. Interrupted run (`SELL04_STOP_AFTER=demo`): the demo task's handoff carries the next step; the next run resumes at the trial task and creates only the trial and next-task records (2 `task_created`).

## Real cost

| Item | Cost |
|---|---|
| One worker session (this branch) | 1 worker-session budget, spent 1; tokens are accounted in the round ledger |
| `test_validator.py` (27 tests incl. replay) | about 30 s |
| One full replay (`measure` 4.4 s + `trial` 0.9 s + harness calls) | about 12 s |
| `measure_parallel_verify.sh --seat-seconds 1` | about 5 s (two 1 s seat holds concurrent + two serial) |
| External service spend, customer contact, publishing | 0 — offline only |

## What is simulated and what is not

- **Simulated:** the trial (three offline scripted reviewers running the demo's Try action in scratch directories, `real_users=0`), and the owner's authorization answer (recorded through `harness ask answer` in the scratch home, not a human typing it).
- **Modelled here, not measured:** the #9 contention as a synthetic model of the pre-fix fixed seat (two scripted workers on one seat lock, 1 s seat, 0.1 s poll; harness is not run) — not the full `make verify`. The full #18 measurement is [`experiments/rsi-006/results/full-gate-metrics.json`](../rsi-006/results/full-gate-metrics.json).
- **Recorded from #18 (2026-12-24):** the four #18 metrics in the opportunity record (until then `pending`, `value: null`, note `待 #18 实测`); the synthetic model does not fill them, the partial #18 data (n=1, golden corpus only) is not treated as a result, and `human_minutes` 0.0 is a scripted run, not a team's human time.
- **Not done (needs separate authorization):** publishing the demo, contacting customers, telemetry, real user validation, paid validation.

## Next hypothesis

If the seller-workflow pack is published as its own org pack remote and one real team runs the demo Try action under an explicit authorization ask, then the record can move `validations.user` from `not_started` to `passed` only with recorded `user_validation` evidence, and the validator will refuse any effect claim until then. Falsifier: a real trial where the Try action does not reproduce on the team's own repository, or where the record passes validation with a simulated trial cited as user validation.
