# Independent delivery verification pilot

[简体中文](README.zh-CN.md) · [Backlog with dependencies and acceptance criteria](backlog.json) · [Frozen contract](contract.json) · [Verifier area](verifier/README.md)

Base 906ee78, December 23, 2026; V01–V05 implemented on `codex/idv-pilot` (merged with main 72448a6). Estimates and thresholds are proposals. The release owner needs to know which promise lacks proof, who can fix it and when a decision is necessary. Run in shadow mode without changing merge, deployment or closure decisions.

**Status: V01–V05 are implemented and offline-verified; the pilot is not a real independent acceptance.** Signer identity, probe, clock and pins are simulated; the blind test is an offline synthetic holdout run from the same repository. V06 (#128) hands a claim between two isolated directories on one machine; a handoff between two real agent tools is **unverified**. V07+ (#129–#132) are not started.

## First delivery report

A fictional two-guest booking should cost CNY 200. Both repositories pass local checks. The web revision matches a2 (E1), but the running API is b1 instead of b2 (E2). Even a price of 200 (E3) cannot establish behavior on b2. Fail the release, ask the release owner to check the deployment, then recheck only API and price. Retain the first result. An unavailable probe means insufficient evidence.

## Boundaries

Freeze the task, criteria, dependencies, severity, sources and validity before work. Pin the target manifest separately at delivery, independently of observed revisions. Version amendments with reasons. A verifier reads the environment, revisions, probe results, time, verifier version and identity from independent read-only sources. Bind contract and evidence digests for consistency. Missing, stale, conflicting, inapplicable or untrusted evidence is insufficient. A valid contradiction fails. Fail outranks insufficient, which outranks pass. Old tasks without contracts remain unevaluated.

Emit JSON and a human summary with reasons and affected checks. Import restores history only. Never execute commands from reports or export raw logs, credentials or customer data by default. Use temporary HOME and HARNESS_HOME for experiments. Product changes require make verify, real CLI tests, legacy compatibility and bilingual documentation.

Reuse rust/src/evidence.rs and record.rs for observations and closure facts, rsi_reverify.rs (#21) for frozen paired tests, bundle.rs (#29) for handoff, economics/ledger.rs (#17) for token and fee accounting. Connect #20, #35 and #105 to comparisons, requirements and invalidation respectively. Keep rules local given the 7/7 false blocks in [RSI-012](../rsi-012/README.md). Defer automatic rework, mandatory gates, marketplaces and routing.

## Sequence and gates

| Week | Work | Prerequisites | Person-days |
|---|---|---|---:|
| 1 | V01 freeze contract, V02 fixtures, V03 evidence model, V04 verdicts, V05 report | V01 → V02 and V03, V03 → V04, V02 + V04 → V05 | 7.5 |
| 2 | V06 cross-agent replay then V07 shadow observation | V05 | 3.5 |
| 3–6 | V08 paired trial then V09 review | V07 passes | 7 |
| 7–12 | V10 native agent comparison on fresh tasks | V09 passes | 5 |

Allow extra sampling time. Keep answers with an independent verifier. Run 12 hidden cases twice with identical correct verdicts. Include three valid deliveries, three failures (wrong revision, wrong price, incompatible pair) and six insufficient cases (missing, stale, wrong environment, conflicting, self-certified, replaced contract). Preserve failures and rotate holdouts after changes.

Take ten consecutive eligible two-repo deliveries with readable targets, runtime and independent review. Log exclusions. Seal the original decision first, have a third party retest and a business owner settle disputes. Require at least eight determinate verdicts and no critical false acceptance. Shadow results cannot establish time savings.

Pair 30 distinct tasks across B (current system) and C (independent verification added), 60 isolated executions. Fix model version, budget, starting state, environment and deadline. Randomize order, rotate reviewers, blind adjudication to arm and verdict, keep failures and timeouts and track corrections for seven days. Report counts and paired 95% bootstrap intervals by task. Rare-event safety remains unproven.

Divide all human reading, approval, follow-up, review and rework minutes by timely independently correct deliveries. Stop expansion at zero correct deliveries. Separate research adjudication. Report false acceptances per adjudicated pass, false rejections per correct task, coverage, insufficient results, timely correct counts, tokens, fees and elapsed time. Keep missing values explicit. Never substitute message counts for minutes.

Expand only with at least 20% lower minutes, interval supporting improvement, no decline in timely correct count, no higher false acceptance rate, zero critical misses and at most 25% higher fees per correct delivery. Missing cost or inconclusive intervals require review. A 50% saving remains aspirational. Stop immediately on critical false acceptance, disclosure or release interference. Narrow to high-risk cases if quality improves with more work. Stop if effort increases without quality gains. Expansion authorizes another experiment only.

## Verifier and executor split

- **Verifier side** (`verifier/`): the frozen contract record (`frozen-contract.json`, written by `freeze.py`), the 12 holdout cases and answer key (`holdout/`), the simulated read-only probe (`probe.py`), the blind runner (`blind.py`, `blind.sh`), the human report (`report.py`) and the recorded results (`results/`).
- **Executor side** (`pilot.py`, `handoff.py`, `fixture.py`, `contract.json`, `samples/`): sees only a claim, a contract, pins `(digest(contract), digest(manifest))` and a manifest, and returns an `idv.report/v1` report. It never reads `verifier/`; `blind.py` runs `evaluate` in a fresh temporary directory holding only `pilot.py`, `contract.json`, `fixture.py` and a thin driver.

## Status of V01–V05

| Item | Issue | How the acceptance is met |
|---|---|---|
| V01 freeze contract | #123 | `verifier/frozen-contract.json` records version `v1`, `sha256(contract.json)`, signer role `independent verifier` (name simulated), fixed `frozen_at`, reason and the pinned criteria (task, expected quote 200, severity, sources, max_age 300 s, offline budget). `freeze.py freeze` refuses to overwrite; `--amend --reason ... --version vN+1` writes a new version and keeps the old record. `freeze.py check` fails when `contract.json` or the frozen record was modified; a modified contract yields `insufficient`, `reason: binding`. Limits and failure samples are in `verifier/README.md`. |
| V02 holdout and probe | #124 | `verifier/holdout/cases.json` has 12 synthetic cases built from the same two-repo fixture: 3 valid (normal, edge of max_age, redeployed-fixed), 3 errors (wrong API revision, wrong quote, incompatible pair), 6 insufficient (missing, stale, wrong environment, conflicting duplicates, self-certified, replaced contract). The answer key is read only by `verifier/blind.py`; a test runs `evaluate` in an executor-only copy without `verifier/` and gets the same report. `verifier/probe.py` is the simulated read-only probe. |
| V03 claim, manifest, observations | #125 | `manifest.json` (`idv.manifest/v1`) is pinned separately from observations; `pins = (digest(contract), digest(manifest))` and the claim's `targets` must equal the pinned manifest. `samples/` holds versioned claim (v1 legacy and v2), manifest, report, recheck and unevaluated examples with parsing tests. Changing a target SHA, a manifest field, an observation or the contract changes the digest or fails binding. Reports carry evidence ids and digests only, no raw source/actor/environment text. |
| V04 verdicts and invalidation | #126 | Three states with priority fail > insufficient > pass; dependency propagation; a version change invalidates only bound checks (api and the dependent quote; web stays pass); missing evidence never passes; evaluation is read-only and keeps `closed_state_unchanged: true`; `recheck_only(report, claim, contract, pins, now, manifest)` takes its verdict from `evaluate` on a fresh claim, requires the first report's contract and manifest and a later observation for every `recheck` item, and preserves `first_failure`. |
| V05 report and blind test | #127 | `verifier/report.py` prints the Chinese summary (conditions, expected, observed, verdict and action; overall conclusion; minimal recheck scope; who handles it) plus paired JSON. `verifier/blind.py` / `blind.sh` run the 12 cases twice in fresh isolated processes, compare to the key, and run the repair scenario. Results: 12/12 in round 1, 12/12 in round 2, both rounds agree, repair scenario passes (`idv-blind-ok cases=12 rounds=2 hits=24/24`); recorded in `verifier/results/blind-round1.json`, `blind-round2.json`, `blind-summary.json` and `repair.json`. |

## V06 handoff and replay (#128)

`handoff.py export` packs the contract, manifest, claim, digests and the exporter's own report, which is history only. `import` checks the package and restores that history with the result `unverified`. `replay` checks the package, re-reads the runtime through `verifier/probe.py` in a fresh process and temporary directory, and evaluates only those new observations. The receiver holds the contract, manifest and package digests separately from the package.

| Scenario | Result | Why |
|---|---|---|
| Clean replay | `pass` | all three checks observed again |
| API revision changed since the handoff | `fail` | recheck `api, quote`; `version_changes` names the old and new revision |
| Tampered package | `refused` | a part no longer matches its digest |
| Another, self-consistent package | `refused` | does not match the separately held package digest |
| Prior pass, probe unreachable | `insufficient` | the old pass is not inherited |
| No second executor | `unverified` | `no-second-executor` |

A blank executor id and a replay dated before the handoff are refused. Ids are compared trimmed and without case.

`verifier/handoff_run.py` runs each scenario with two fresh Python processes in two temporary directories and records it in `verifier/results/handoff.json`. **These are two isolated directories, not two machines or two agent tools.** Each record lists the executors that took part (only `python-process`) and says `cross_tool: unverified`. Executor ids are self-declared. The backlog's output for V06, a record from two kinds of executor, is therefore still open.

## Local replay

Run from this directory with Python 3.9+ and Git. Standard library only.

```sh
python3 -B verifier/freeze.py check
sh verifier/blind.sh
python3 -B verifier/tests/test_verifier.py
python3 -B verifier/handoff_run.py
python3 -B verifier/tests/test_handoff.py
python3 -B -m unittest -v test_pilot
```

`sh verifier/blind.sh` prints `idv-blind-ok cases=12 rounds=2 hits=24/24` only when all 24 verdicts match the key, both rounds agree and the repair scenario passes; otherwise it exits non-zero. Public regression (`test_pilot.py`, 4 tests) and the blind run are reported separately: public samples never count as blind.

Two temporary repos simulate deployment and pricing with a fixed clock. No real browser or deployment. In real trials the verifier retains the contract digest before implementation and the target digest at delivery. Demo pins are generated in process and identity strings are simulated. Public regressions cannot count toward blind acceptance. The signer here is simulated: this is not a real independent acceptance sign-off. Independent reviewers must hold V02 answers and run V05 twice outside this repository.
