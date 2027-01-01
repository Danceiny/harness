# What does one qualified delivery cost?

[简体中文](deliveries.zh-CN.md)

Run the [synthetic example](../rust/tests/fixtures/deliveries.json) from the repository root. Keep the source file so you can look up the attempt, event and call IDs in the JSON report.

```sh
cargo run --manifest-path rust/Cargo.toml -- record --deliveries rust/tests/fixtures/deliveries.json --json
```

With a version that includes this option, run `harness record --deliveries FILE --json`. Omit `--json` for a summary. Plain `harness record` still compares task closures. The file supplies the projects and window. Leave out `--project` and `--period`. This mode reads an explicit local export. It never contacts a customer, uploads history or infers a business relationship.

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
