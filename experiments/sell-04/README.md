# SELL-04 · Opportunity pack: customer problem → engineering task → evidence

Issue [#35](https://github.com/Danceiny/harness/issues/35) (roadmap #14). A reusable Seller workflow sample that runs offline in this repository: one `opportunity_id` links the audience, problem source, hypothesis, owner, budget, experiment, tasks, evidence, trial result and decision. Channel logic (publishing, contacting customers, telemetry) stays out of the Rust core and out of this pack.

**Conclusion.** The chain #9 → #18 → demo draft → simulated trial → next task replays in a scratch `HARNESS_HOME` with the existing harness commands (`task`, `checkpoint`, `handoff`, `prove`, `ask`, `dod`, `done`), the record validates (`ok=true`, `stage=ready`), a second run resumes from the handoff and creates no duplicate task or evidence, and the refusal rules hold (19/19 tests). No product code changed; the format, validator and sample are plain files under `experiments/sell-04/`.

## What is here

| Path | What it is |
|---|---|
| `opportunity.json` | The worked example: the validated `harness.sell.opportunity/v1` record for `opp-parallel-verify-wait` |
| `validate_opportunity.py` | Minimal stdlib-only validator: required fields and the workflow rules (exit 0 valid, 1 refused, 2 unreadable) |
| `test_validator.py` | Tests: every refusal path of the validator and the replay (interrupt, resume, no duplicates) |
| `replay_sell04.sh` | The replay: measure → demo draft → owner authorization ask → simulated trial → next task; idempotent and resumable |
| `measure_parallel_verify.sh` | Scaled reproduction of #9 with the #18 measurement: two concurrent seat-lock workers vs a serial control, results isolated per commit |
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
The same `opportunity_id` (here `opp-parallel-verify-wait`) is on the record, the trial result, the summary and the task goals.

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
| Decision | `decision.{status,note}` and `next_task` | continue → package seller-workflow org pack |

Evidence kinds: `measurement`, `demo`, `trial_simulated`, `trial_real`, `user_validation`, `payment`.
Statuses: evidence `recorded`/`planned`; authorization `not_requested`/`pending`/`granted`/`denied`; trial `not_started`/`completed`/`failed`; validation `not_started`/`passed`/`failed`/`not_applicable`; decision `pending`/`continue`/`change`/`stop`.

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
| Duplicate `task_id` in `tasks[]` | `duplicate_task` | `refused` |

The three ledgers are never merged: `technical` needs measurement/demo/trial evidence, `user` needs recorded `user_validation` or `trial_real` evidence (a simulated trial never counts), `paid` needs recorded `payment` evidence. `kind = "internal_refactor"` may skip the market steps (`user`, `paid` = `not_applicable`); `kind = "external"` may not.

```sh
python3 experiments/sell-04/validate_opportunity.py experiments/sell-04/opportunity.json
```

## Reproduce

From the repository root. Everything runs in a scratch `HARNESS_HOME` and scratch repository; nothing touches the real `~/.harness`, no network, no publishing, no customer contact, no telemetry.

```sh
(cd rust && cargo build --locked --bin harness)     # or use an installed harness on PATH

# 1. The tests: 18 validator refusal paths + the replay (interrupt, resume, no duplicates)
python3 experiments/sell-04/test_validator.py --bin target/debug/harness

# 2. The replay in a fresh scratch world (records evidence ids, writes the record)
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-replay

# 3. Run it again: it resumes from the handoff and the closed tasks, creating nothing new
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-replay

# 4. Interrupt after the demo draft, then resume from the handoff
SELL04_STOP_AFTER=demo sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-int
sh experiments/sell-04/replay_sell04.sh --bin target/debug/harness --root /tmp/sell04-int

# 5. The #9/#18 measurement alone (concurrent seat-lock workers vs serial control)
sh experiments/sell-04/measure_parallel_verify.sh --seat-seconds 1

# 6. Validate the worked example record
python3 experiments/sell-04/validate_opportunity.py experiments/sell-04/opportunity.json
```

What a run does, step by step (all in the scratch repo, with the harness binary named by `--bin`):

1. `harness setup --name "Seller Demo" --role seller --id seller-demo` and a scratch `.harness/project.toml` pinning the pack (`[packs] remote = "experiments/sell-04/pack"`, `[domains] ids = ["seller-workflow"]`).
2. **Measure** — task `Measure parallel verify contention`; `harness prove -- sh experiments/sell-04/measure_parallel_verify.sh --seat-seconds 1`; `harness checkpoint`; `harness dod attest D1`; `harness done`.
3. **Demo draft** — task `Draft seller demo`; writes `demo/demo-draft.md`; `harness prove -- sh experiments/sell-04/check_demo_draft.sh demo/demo-draft.md`; `harness checkpoint`; `harness dod attest D1 D2`; `harness done`.
4. **Simulated trial** — task `Run simulated trial`; `harness ask add` → `harness ask send` → `harness ask answer` (the owner's authorization, recorded offline); `harness checkpoint`; `harness prove -- sh experiments/sell-04/trial_simulate.sh demo/demo-draft.md --reviewers 3`; `harness checkpoint`; `harness dod attest D1 D2`; `harness done`.
5. **Next task** — task `Package seller-workflow org pack` (`harness task new … --layer module`), `harness task relate` to the demo and trial tasks, `harness checkpoint` with the next step; stays open.
6. `harness prove -- sh experiments/sell-04/check_pack_binding.sh`; builds the opportunity record from the task ids and evidence ids; validates it; writes the record, trial result and summary into the scratch repo's pack `results/` directory.

`--record DIR` copies the opportunity record, trial result, summary and evidence metadata there (the files under `results/` in this directory came from one such run). `--out FILE` writes the JSON replay result.

## Worked example: the chain #9 → #18 → demo draft → simulated trial → next task

Recorded in a scratch home (`HARNESS_HOME=/tmp/sell04-worked2/home`, scratch repo `/tmp/sell04-worked2/repo`) with the binary built from this branch; metadata copies are in `results/evidence/`, the record in `opportunity.json`, the replay result in `results/replay-result.json`.

| Step | Task id | Evidence id | Result |
|---|---|---|---|
| Pack binding (seller-workflow named in the brief) | `T-sell04-20261221-measure-parallel-verify-contenti` | `E-20261221-735230` | `pack_binding=ok pack=seller-workflow brief=yes` |
| Measure #9 with the #18 script | `T-sell04-20261221-measure-parallel-verify-contenti` | `E-20261221-20dffe` | `contention_reproduced=yes serial_clean=yes results_isolated=yes` (4.77 s) |
| Demo draft | `T-sell04-20261221-draft-seller-demo` | `E-20261221-4e2b37` | `demo_draft=valid sections=4 evidence_cited=yes simulated_marker=yes` |
| Simulated trial (owner ask `Q-…` answered offline) | `T-sell04-20261221-run-simulated-trial` | `E-20261221-c2c626` | `simulated_trial=pass reviewers=3 real_users=0` (1.75 s) |
| Next task | `T-sell04-20261221-package-seller-workflow-org-pack` | — (open, `layer=module`) | next: package the seller-workflow pack; user and paid validation not started |

Evidence ids are SHA-bound to the scratch repo's commits and live in the scratch home, so the ids above are the ones from that recorded run; a fresh run prints its own ids. The evidence metadata copies keep the command, task, exit code, duration and commit.

Second run on the same scratch root: `task_created` 0, every step `resumed: task … already closed`, `evidence_exists … (not recorded again)`, 4 tasks and 5 evidence rows in total. Interrupted run (`SELL04_STOP_AFTER=demo`): the demo task's handoff carries the next step; the next run resumes at the trial task and creates only the trial and next-task records (2 `task_created`).

## Real cost

| Item | Cost |
|---|---|
| One worker session (this branch) | 1 worker-session budget, spent 1; tokens are accounted in the round ledger |
| `test_validator.py` (19 tests incl. replay) | about 30 s |
| One full replay (`measure` 4.8 s + `trial` 1.8 s + harness calls) | about 12 s |
| `measure_parallel_verify.sh --seat-seconds 1` | about 5 s (two 1 s seat holds concurrent + two serial) |
| External service spend, customer contact, publishing | 0 — offline only |

## What is simulated and what is not

- **Simulated:** the trial (three offline scripted reviewers running the demo's Try action in scratch directories, `real_users=0`), and the owner's authorization answer (recorded through `harness ask answer` in the scratch home, not a human typing it).
- **Measured here:** the #9/#18 contention as a scaled reproduction (two workers on one seat lock, 1 s seat, 0.1 s poll) — not the full 20-minute `make verify`; the full #18 measurement is tracked in #18.
- **Not done (needs separate authorization):** publishing the demo, contacting customers, telemetry, real user validation, paid validation.

## Next hypothesis

If the seller-workflow pack is published as its own org pack remote and one real team runs the demo Try action under an explicit authorization ask, then the record can move `validations.user` from `not_started` to `passed` only with recorded `user_validation` evidence, and the validator will refuse any effect claim until then. Falsifier: a real trial where the Try action does not reproduce on the team's own repository, or where the record passes validation with a simulated trial cited as user validation.
