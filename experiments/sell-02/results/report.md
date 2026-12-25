# SELL-02 second-company deployment report (issue #33)

- schema: `harness.sell.second-deployment/v1`
- as_of: 2026-12-22T00:00:00Z
- provenance: **synthetic** (two fictional companies; no real customer, no publishing, no telemetry)
- sources: 344 facts, all re-read from the upstream experiment files

## Conclusion

On the synthetic trial there is no consistent evidence the second deployment is cheaper: on the successful model call the second company Org Pack draft cost more ($3.0385 vs $2.3274) with fewer turns (25 vs 50) and fewer review edit rows (3 vs 5), while including each company's failed attempts it cost less ($6.0721 vs $6.7172, since the first company needed two failed calls). Reuse matches the manual check at equal quality: 1.0 -> 0.0 estimated owner minutes, 0 owner approvals to adopt (per-check latency is not claimed: the recorded 196.91 -> 49.35 ms was a single load-dependent sample and reversed when re-measured on 2026-12-24). Payback happens only when the wait saved by parallel lanes covers the model cost at the customer's rate: 5 scenarios pay back (0.17 to 3.26 qualified deliveries), 3 never do (single lane with no wait saved; low rate against a capped model failure).

## The four cost categories (second company's view)

| Category | Items | measured | estimated | assumption | unknown | counted USD low | counted USD high | unknown items |
|---|---|---|---|---|---|---|---|---|
| 一次性配置 (one-time setup) | 15 | 9 | 3 | 1 | 2 | 3.4915 | 6.5251 | one_time_setup.org_pack_review_minutes, one_time_setup.second_company_sample_task_usd |
| 持续管理 (ongoing management) | 7 | 5 | 1 | 0 | 1 | — | — | ongoing_management.human_minutes_per_task |
| 模型费用 (model spend) | 7 | 5 | 0 | 0 | 2 | 0.1760 | 3.0606 | model_spend.candidate_timeout_failure_usd, model_spend.second_company_task_spend_usd |
| 客户专属资产 (customer-specific assets) | 8 | 6 | 0 | 0 | 2 | — | — | customer_specific_assets.maintenance_human_minutes_per_month, customer_specific_assets.maintenance_model_usd_per_month |

Unknown items stay empty (null), never 0: one_time_setup.org_pack_review_minutes, one_time_setup.second_company_sample_task_usd, ongoing_management.human_minutes_per_task, model_spend.candidate_timeout_failure_usd, model_spend.second_company_task_spend_usd, customer_specific_assets.maintenance_human_minutes_per_month, customer_specific_assets.maintenance_model_usd_per_month.

## Equal-quality comparison (manual vs reuse, two opposite approval rules)

| Org | Arm | Check median ms (one run, load-dependent) | Owner minutes (est.) | Missed reviews | False blocks | Configuration files |
|---|---|---|---|---|---|---|
| A | original | 0.00 | 0.0 | 8/8 | 0/4 | 0 |
| A | manual | 196.91 | 1.0 | 0/8 | 0/5 | 3 |
| A | reuse | 49.35 | 0.0 | 0/8 | 0/5 | 4 |
| B | original | 0.00 | 0.0 | 0/0 | 0/7 | 0 |
| B | manual_copy_a | 11.93 | 0.0 | 0/0 | 7/7 | 3 |
| B | reuse | 43.56 | 0.5 | 0/0 | 0/7 | 4 |

- **A** — equal quality: **true**. equal quality; reuse needs no owner correction (0.0 vs 1.0 estimated min); reuse has one more file (4 vs 3) and an 11-field local policy. No per-check latency difference is claimed: the recorded 196.91 ms -> 49.35 ms was a single load-dependent sample and reversed when re-measured on 2026-12-24
- **B** — equal quality: **false**. no benefit for B: original 0 missed / 0 false blocks, reuse 0 missed / 0 false blocks; copying A's check would false-block 7/7; candidate withdrawn and B reverted

First qualified delivery (second company, USD range): **3.4915 – 6.5251**; rule setup adds 1.0 estimated owner minute (manual) or 0.0 (reuse).

## Payback range by task volume (5 / 20 / 100 qualified deliveries)

One-time setup: **$3.4915 – $6.5251** (second company Org Pack draft + assumed sample task). Value per delivery = wait saved (min) × rate ($/min); net = value − model cost.

| Scenario | Wait saved (min) | Rate ($/min) | Model cost ($) | Net / delivery ($) | Payback deliveries (fractional, low..high setup) | First whole delivery (low..high) | @5 | @20 | @100 |
|---|---|---|---|---|---|---|---|---|---|
| s1_base | 5.060 | 1.00 | 0.1760 | 4.8840 | 0.71 – 1.34 | 1 – 2 | pays_back | pays_back | pays_back |
| s2_base_capped_model | 5.060 | 1.00 | 3.0606 | 1.9994 | 1.75 – 3.26 | 2 – 4 | pays_back | pays_back | pays_back |
| s3_conservative_rate | 5.060 | 0.50 | 0.1760 | 2.3540 | 1.48 – 2.77 | 2 – 3 | pays_back | pays_back | pays_back |
| s4_optimistic_max | 10.299 | 2.00 | 0.1760 | 20.4220 | 0.17 – 0.32 | 1 – 1 | pays_back | pays_back | pays_back |
| s5_never_single_lane | 0.000 | 1.00 | 0.1760 | -0.1760 | never (wait saved is 0 (single lane, no contention)) | never | never | never | never |
| s6_never_low_rate_capped_model | 5.060 | 0.50 | 3.0606 | -0.5306 | never (value per delivery ($2.5300) is below the model cost ($3.0606)) | never | never | never | never |
| s7_never_median_wait_low_rate_capped | 4.892 | 0.50 | 3.0606 | -0.6146 | never (value per delivery ($2.4460) is below the model cost ($3.0606)) | never | never | never | never |
| s8_only_max_wait_low_rate_capped | 10.299 | 0.50 | 3.0606 | 2.0889 | 1.67 – 3.12 | 2 – 4 | pays_back | pays_back | pays_back |

Pay-back scenarios: **5**, cannot pay back: **3** (s5_never_single_lane, s6_never_low_rate_capped_model, s7_never_median_wait_low_rate_capped). Payback point range across pay-back scenarios: **0.171 – 1.7463 deliveries** (low setup) / **0.3195 – 3.2636** (high setup).

Assumptions (all explicit, see payback.json): A1 An engineering minute is valued at $0.50 / $1.00 / $2.00 per minute ($30 / $60 / $120 per hour).; A2 Wait saved per qualified delivery is the RSI-006 serial-minus-concurrent wait: min 0.0, median 4.892, mean 5.060, max 10.299 minutes.; A3 Model spend per qualified delivery is $0.1760 (success only) or $3.0606 (one capped failure); the timeout-killed attempt's cost is unknown.; A4 The second company's sample task costs the same as harness-rd's sample task ($0.4531); it was never run on Pinecone Desk.; A5 One-time setup is the second company's Org Pack draft ($3.0385, or $6.0721 including its capped failure) plus the assumed sample task ($0.4531): $3.4915 to $6.5251.; A6 Ongoing maintenance costs 0 USD/month for a self-hosted deployment; maintenance human minutes per month are unknown.; A7 There is no vendor price in this model: customer cost = what the customer spends (setup + model spend + maintenance), not what a vendor charges. SELL-01 pricing stays unpriced.; A8 Volumes of 5 / 20 / 100 qualified deliveries accrue straight-line with no ramp-up; all of them save the same wait per delivery.

## Take-away assets and pilot acceptance

| Asset | Take away | Where it lives | Fields to check |
|---|---|---|---|
| Customer Org Pack (the company's own pack repository) | copy_the_directory | the customer's own org pack git repository (manifest.toml at its root) | manifest.toml [org].id; packs craft/stack/domain ids and paths; bindings under domains/custom/*/bindings (5-9 files each); seats.json; open-questions.md; approval.json (approved/in_force); site.project.toml |
| Local policy JSON (the customer's approval rule as data) | copy_the_file | the customer's site repository, scripts/policy.json | schema; requires_approval; when requires_approval=true: subject_glob, approval_glob, subject_key, approver_key, decision_key, approved_value |
| Rule record (owner, scope, version, revoke) | copy_the_file | the customer's site repository, .harness/rules/<rule-id>.json | id; owner; scope; version; revoke |
| Regression check scripts | copy_the_directory | the customer's site repository, scripts/review-check.sh or scripts/approval-gap.py + scripts/publish.sh | manual check case list or policy file; publish gate call; exit codes 0/1 |
| Project contract (.harness/project.toml: gate and DoD items) | copy_the_file | the customer's site repository, .harness/project.toml | [gates].verify; [[dod.item]] id/text/run; [packs].remote and rev |
| Task record as a portable bundle (harness task export) | export_with_command | written wherever the customer runs `harness task export <id> --out <file>` | schema; task_id; not_carried; task; handoff; asks; evidence[] with files[].sha256 and size |
| Evidence records (command, exit code, commit, full output) | export_with_command | engineer home: evidence/<project>/<day>/<E-id>/, and inside task bundles when referenced | id; exit_code; head; command; duration_s; artifacts |
| Closed-task export bundle (EKB snapshots + Org Pack candidate + correction record + PR draft) | copy_the_directory | the export directory named in the pilot's report (optional [archive] command writes closed-task snapshots there) | EKB snapshots per closed task; Org Pack candidate files; correction record; PR draft |
| Engineer memory and lessons | not_carried_by_bundle | engineer home: memory/<name>.md and lessons.jsonl | memory/<name>.md with front matter; lessons.jsonl lines |
| Inbox messages, journal and session transcripts | not_carried_by_bundle | engineer home: inbox/inbox.jsonl, journal/<YYYY-MM>.jsonl, sessions/ | inbox/inbox.jsonl; journal/<YYYY-MM>.jsonl; sessions/ |
| harness binary and universal playbooks | copy_the_directory | installed by the customer's own install (bin/harness) | license; version |

Not carried by a task bundle (`harness::bundle::NOT_CARRIED`, 10 items): leases, auth requests and grants, the focus pointer, other tasks, memory and lessons, inbox messages, the journal, evidence artifacts and session transcripts, the micro-change ledger (decisions.tsv) and the EKB publish record (ekb.json), the engineer's identity and policy.

| Pilot step | What the customer checks | Pass condition | Status today |
|---|---|---|---|
| P1 Org Pack delivered and valid | The company's pack validates against the MECE rules and names the company's own seats and open questions | validator exit 0; manifest, bodies, bindings, site pin, approval all valid | passed_synthetic |
| P2 Local policy matches the customer's written rule | Whether the policy file says requires_approval true (with 9 fields) or false (2 fields), and that the field values match the written rule | policy.json validates (schema harness.approval-gap.policy/v1) and a human confirms it matches the rule | passed_synthetic |
| P3 The check catches a real violation and blocks a legitimate action never | Missed reviews = 0 on violations, false blocks = 0 on legitimate publishes | missed = 0 and false_blocks = 0 | passed_synthetic |
| P4 First qualified delivery | One real task passes the site gate and the Definition of Done and closes, on a reviewed change if the rule requires approval | dod check done=true and done exit 0 on the exact commit | passed_synthetic |
| P5 Task export and import round-trip | A task exports to a portable bundle and imports into a fresh home with every SHA-256 intact | import exit 0; tampering with a digest is refused | passed_synthetic |
| P6 Take-away asset list checked item by item | Every item in take_away_assets is present and readable after stopping | all listed assets copied or confirmed not customer-specific | passed_synthetic |
| P7 Cross-organization isolation | Another organization on the same machine cannot read this organization's worker record, evidence or team board | worker show and evidence show refused; team board redacted | passed_synthetic |
| P8 Stop-service drill | Stop harness and confirm the customer still has the listed assets and none of the data is stranded | every stays_with_the_customer item is still present; nothing listed as not_carried is lost without a copy | not_tested |
| P9 Human minutes measured (not estimated) | Time a person on the pilot's human steps (reading the report, deciding, reviewing) | human_minutes recorded for the pilot with measured=true | needs_real_customer |
| P10 Model spend per real task recorded | Each real task's model cost (and failed attempts) is recorded | cost per qualified delivery known, unknown attempts marked unknown (never 0) | needs_real_customer |
| P11 Price and payment | Whether the customer pays and how much (vendor price is unpriced in SELL-01) | not applicable to this pilot | not_applicable |
| P12 Market validation stays open | Synthetic pilot results are never reported as market validation or purchase | market_validation.todo = true and purchase_claimed = false until a real customer buys | passed_synthetic |

Assumptions that still need a real customer: V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12 (see inputs/assets.json).

Market validation: **todo=True**, purchase_claimed=False, status=open.

