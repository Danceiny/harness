# What does one qualified delivery cost?

[简体中文](deliveries.zh-CN.md)

## Everyday work needs no enrollment

Suppose a release check fails and a formatter passes. On return, `harness brief --resume` shows the last pass and points to the other check's failure. Once the same command passes, that pointer clears. Reviewers can still find the original failure.

- `harness review` brings in checks for a matching local task. Failures and retries come first. The branch page shows references and revision context without command arguments. Task history cannot establish the state of a branch.
- `harness done` summarizes the task from the project's existing evidence index. It points to the last failing check when one remains. There is no new form or gate.
- `harness record` shows coverage, tasks with checks, indexed runs, nonzero exits, commands later passing and commands last failing for each period. Older tasks without snapshots have unknown coverage. Retries match by a local digest of the full command. When older entries share a display, Harness checks the sealed metadata locally and matches the full commands. It checks at most 64 candidate records, 64 KiB per metadata file and the final 4 MiB of the seal chain. Missing, altered or out-of-range records stay separate. It does not rewrite historical closures. Identical commands can span revisions and environments.

Local summaries work by default. Existing authorized [aggregate reporting](telemetry.md) automatically counts closures, closures with checks, checks, nonzero exits, commands later passing and review pages that displayed evidence. It sends no tasks, command text, digests, logs or evidence IDs. Without an authorized route the facts stay local. Reporting failures cannot block work.

The optional business records below link multiple tasks, explicit human time and recipient feedback. Checks, waits and closures cannot establish labor savings or acceptance.

## Replay a business cohort

Run the [synthetic example](../rust/tests/fixtures/deliveries.json) from the repository root. Keep the source file so you can look up the attempt, event and call IDs in the JSON report.

```sh
cargo run --manifest-path rust/Cargo.toml -- record --deliveries rust/tests/fixtures/deliveries.json --json
```

With a version that includes this option, run `harness record --deliveries FILE --json`. Omit `--json` for a summary. Plain `harness record` still compares task closures. The file supplies the projects and window. Leave out `--project` and `--period`. This mode reads an explicit local export. It never contacts a customer, uploads history or infers a business relationship.

## Prepare a review and track the delivery

Run `harness delivery review -t TASK` on an existing local task. It lists intact run IDs, failed attempts, revision drift, dirty files as a flag, missing checks and the evidence cited by each completion item. It runs no tests and grants no approval. Review other repositories separately. Use `--json` for a machine-readable handoff. No enrollment is required.

For explicit business tracking, link each task once. The example below uses synthetic references. Replace them with short references you can verify locally. Use the task in hand or add `-t TASK`, including after closure.

```sh
harness delivery track --id order-9 --link request-9 --kind portal --complexity small --model m1
harness delivery review --record-use
harness delivery use --capability portal-probe --version abc123 --evidence probe-run-91
harness delivery effort --entry person-91 --activity review --minutes 4 --wait 45 --evidence note-91
harness delivery effort --entry person-92 --activity repair --minutes 2 --evidence note-92 --complete
harness delivery outcome --entry ship-9 --event delivered --source operator --evidence release-9
harness delivery outcome --entry accepted-9 --event accepted --source recipient --evidence receipt-9
harness delivery report
harness delivery report --export > cohort.json
harness record --deliveries cohort.json --json
```

- Use stable entry IDs across retries. Replaying the same observation is safe. Contradictory values fail. The start is task creation. Count earlier work on its own linked task. Give every attempt for a request the same delivery labels. Use `--case` and `--arm` only for actual matched experiments.
- Record active minutes for a decision, review, repair, maintenance or other work. Track waiting separately. With partial coverage only the known subtotal is available. Add `--complete` to the final entry or repeat that entry with it. Further work reopens coverage. Only after confirming zero use `harness delivery effort --none --evidence receipt-0`. A missing minute value stays unknown.
- `--record-use` attaches a receipt for preparing the review with this version of the tool. It proves preparation only. For external capabilities record the actual execution, its version and a receipt per delivery. Use `harness delivery use --none --evidence inventory-0` for a checked empty inventory. A missing inventory remains unknown.
- Date events with `--at` (RFC3339) or let the command use now. The default follow-up window is seven days. Use `harness delivery report --window 14` for fourteen. The report lists requests needing feedback. Record a rollback with `--event rollback`, a recurrence with `--event reopened` and lost contact with `--event lost_followup`. Keep adverse outcomes in the denominator.
- Only explicit recipient or authorized owner receipts count for acceptance. A technical check, CI run, merge, elapsed time or silent customer provides no such evidence. The operator verifies identity and authority. The command can filter common CI references and source labels, but cannot authenticate a signer.
- Records live in the current engineer's project state. The report reads the linked local task files and never contacts recipients. Export before task cleanup. Use the same business ID across repositories and combine the exported delivery rows at a common cutoff. Inspect references before sharing. No raw command text or conversation is needed.

An acceptance event needs an explicit `source` of `recipient` or `owner`. Earlier files remain readable. Unattributed acceptance stays in `ignored_acceptance` with a reason and cannot qualify a delivery. A `rollback` in the window counts as rework and disqualifies the delivery. A partial `cost.decisions` list must set `decisions_complete` to false.

Each attempt's `capabilities` is an array of objects with `id`, `version` and `evidence`. An empty list means confirmed none. A missing list blocks attribution. Each case needs the same inventory on both baseline runs. The candidate must consistently add or upgrade the same versions across cases without removing unrelated capabilities. Unknown difficulty, type or model blocks the comparison. A receipt is evidence of use, separate from the recipient's later reuse of the result.

## Check the arithmetic

| Delivery | Attempts | Human min | Wait min | Input / output tokens | USD | Time to delivery | At seven days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| A | 3 | 8 | 120 | 9000 / 3000 | 1.00 | 60 min | Accepted and adopted |
| B | 1 | 4 | 0 | 2000 / 1000 | 0.25 | 30 min | Accepted, original defect reopened |

A closes tasks in two repositories and pays for a failed test. Two reminders refer to one approval. Two overlapping hour-long waits add up to 120 minutes of waiting. Elapsed time to first delivery is 60 minutes. The median across A and B is 45 minutes.

Both the qualification and rework rates are 50%. The group spent (8 + 4) / 1 = 12 human minutes, 11000 input and 4000 output tokens and USD 1.25 per qualified delivery. There is only a baseline, so savings are unknown. Remove B's `human_minutes` and the known subtotal is 8, with a `null` human total and unit cost. Other measures remain available.

## Prepare an export

Choose the cohort first, including unfinished and failed work. Include the entire history of costs through `as_of`, even across months. Dividing this month's aggregate usage by this month's closures mixes populations. Use authorized exports and short references. The operator checks the links, evidence and coverage.

1. Supply an RFC3339 cutoff `as_of`, a positive integer `window_days` and an array of `deliveries`. Each has a stable `id`, a reference `link` establishing the association, `kind`, `complexity`, model version `model` and experiment `arm`. Rows in different repositories use the same ID, link and labels for a shared delivery. Rows missing either ID or link stay separate. Independent requests get new IDs. For paired comparisons set `case` to an input revision or digest.
2. Each entry in `attempts` has a globally unique `id`, `project`, `task`, `evidence`, `started_at` and `status`. Use `running`, `failed`, `timed_out`, `merged`, `closed` or `reopened`. Only running attempts omit `ended_at`. Times are RFC3339. Optionally include journal records of kind `closure` or legacy done `task.state` in the top-level `journal` array. Closed attempts match by project, task and end instant. The report retains matching evidence IDs and lists unmatched closures separately. Engineering closure cannot establish customer acceptance.
3. Each attempt's `cost.usage` accepts native usage call records or billing rows as in the fixture. Input tokens exclude cache reads and writes, which appear on individual calls. Call IDs join complementary facts and deduplicate main and delegated calls. Missing prices leave cost unknown. An older meter may already have encoded an unreported count as zero. If the source confirms missing data, use a billing row with that field omitted. In `cost.decisions`, use stable decision IDs and explicit human and waiting minutes. Use absent fields or `null` for missing measurements. Reserve `[]` for observed zero. Conflicting quantities or reuse of one fact across deliveries fail.
4. In `events` supply `id`, `at`, `kind` and `evidence`. The first `delivered` opens an inclusive window of 24-hour UTC days. Qualification requires `accepted` in a completed window without lost follow-up or a veto. Either `rejected` or `reopened` for the original defect vetoes qualification. Missing acceptance, `lost_followup` or an unfinished window leave unresolved outcomes unknown. Record `adopted`, `reused`, `recommissioned` and actual payment `paid` independently. A scheduled follow-up, file overlap or intent to pay is only a lead. A `severe_miss` or `unauthorized` event through the cutoff always vetoes qualification. Future events are ignored. Redelivery cannot restart the window.

## Read the comparison

Each entry in `groups` covers one kind, complexity, model and arm. The file shares one window. Qualification and rework rates each use their own known outcomes as denominator. Inspect the total, unknown and incomplete counts beside them. Elapsed time runs from the earliest attempt to first delivery. The median excludes missing delivery times. Unit cost divides each total across all attempts by the qualified count. Zero qualifiers or an unknown total leave the respective unit cost unknown.

Use existing [VIS-19](../experiments/vis-19/README.md) runs. Put `baseline`, a same-condition `repeat` and the reuse `candidate` in one file with distinct delivery and call IDs. Each arm needs at least three deliveries, one per case, with matching case sets.

Compare human minutes per qualified delivery only on matched, complete observations with stable per-case baseline quality, no open attempts or unlinked attempts or events in that stratum, no regression and no serious incidents. If the absolute change from baseline is at most the absolute difference between the two baseline runs, the report says `within_repeat_variation`. Otherwise it identifies the direction of change in human minutes. One repeat gives a reference for variation. It cannot establish causation, significance or business value. Money, tokens and waiting remain separate. No verdict changes authority.
