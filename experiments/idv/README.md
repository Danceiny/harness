# Independent delivery verification pilot

[简体中文](README.zh-CN.md) · [Backlog with dependencies and acceptance criteria](backlog.json) · [Draft contract](contract.json)

Base 906ee78, December 23, 2026. V01–V05 have started. Estimates and thresholds are proposals. The release owner needs to know which promise lacks proof, who can fix it and when a decision is necessary. Run in shadow mode without changing merge, deployment or closure decisions.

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

## Local replay

Run here with Python 3.10+ and Git.

```sh
python3 -B pilot.py
python3 -B pilot.py --fixed
python3 -B -m unittest -v
```

Two temporary repos simulate deployment and pricing with a fixed clock. No real browser or deployment. In real trials the verifier retains the contract digest before implementation and the target digest at delivery. Demo pins are generated in process and identity strings are simulated. Public regressions cannot count toward blind acceptance. V01 awaits verifier sign-off. Independent reviewers must hold V02 answers and run V05 twice outside this repository.
