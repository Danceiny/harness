# Event format — `harness.sell.funnel.event/v1` and its companions (SELL-06, issue #37)

Three versioned local JSON Lines formats. No network, no telemetry, no Rust core:
`experiments/sell-06/funnel.py` reads them, validates them and computes the funnel report.

| Schema | File | One line is |
|---|---|---|
| `harness.sell.funnel.event/v1` | `events.jsonl` | one individual event (trial start, qualified task acceptance, reuse, paid evidence, opt-out) |
| `harness.sell.funnel.impressions/v1` | `impressions.jsonl` | one aggregated record: impressions, and optionally followers, per channel and period |
| `harness.sell.funnel.tombstone/v1` | `tombstones.jsonl` | one deletion tombstone: a 16-hex local hash of a deleted anonymous trial id, never the raw id |

Aggregated impressions are kept in a separate file and a separate schema from individual events.
They never enter the user-level funnel stages; the report lists them in their own table and the
follower count in its own section.

## `harness.sell.funnel.event/v1`

| Field | Required | Rule |
|---|---|---|
| `schema` | yes | `harness.sell.funnel.event/v1` |
| `event_id` | yes | `ev-[a-z0-9][a-z0-9-]{2,63}`; unique per event (a repeated id is dropped, first wins, counted as duplicate) |
| `campaign_version` | yes | `[a-z0-9][a-z0-9._-]{2,63}` e.g. `sell06-2026-w48`; the report takes one version at a time |
| `channel` | yes | `x`, `github` or `unknown`; `unknown` is listed separately and never merged into `x` or `github` |
| `anonymous_trial_id` | yes | `at-[a-z0-9][a-z0-9-]{2,39}`; an anonymous id, never a name, handle, e-mail or account id |
| `occurred_at` | yes | ISO 8601 UTC timestamp with `Z` or `+00:00`, seconds optional fraction up to 6 digits |
| `event_type` | yes | `trial_started`, `task_accepted`, `reused`, `paid`, `opt_out` |
| `qualified` | `task_accepted` | boolean; only `true` can become a first qualified real task |
| `human_minutes` | no | number ≥ 0 on `task_accepted`; the human minutes on that task. Absent means unknown, never 0 |
| `evidence_ref` | `paid` | non-empty string naming the local payment evidence (invoice or receipt reference) |
| `amount_usd` | no | number ≥ 0 on `paid`; absent means unknown, never 0 |
| `source` | no | where the record came from (e.g. `synthetic: …` or an authorized import reference) |
| `reason`, `note` | no | free text |

Rules the report applies to the events (all tested in `test_funnel.py`):

1. **Validation first.** A missing required field or an invalid value refuses the whole report
   (`ok=false`, `failed_rules` lists e.g. `missing.anonymous_trial_id`, `invalid.channel`), exit 1.
2. **Duplicates.** Two lines with the same `event_id`: the first one wins, the rest are counted in
   `duplicate_events_dropped`; differing content on the duplicate is counted in
   `conflicting_duplicate_event_ids` and still ignored. The same user with two different ids for
   the same stage is merged per user: the earliest `trial_started` is the trial start
   (`duplicate_trial_starts_merged`), the earliest qualified acceptance inside the window is the
   first qualified task (`duplicate_acceptances_merged`) and its `human_minutes` is used.
3. **Order.** Events may arrive in any order and split across several `--events` files. Every
   stage is the earliest matching event by `occurred_at` (ties broken by input order); the report
   is identical for chronological, reversed and split inputs. `data_quality.input_order` says
   whether the file was chronological or `out_of_order`.
4. **Observation window.** A user's first qualified real task counts only when it occurs no later
   than `trial_started + 7 days`. Unqualified attempts (`qualified=false`) and qualified
   acceptances after day 7 are counted apart (`unqualified_task_accepted`,
   `qualified_after_window`). An event after `--as-of` is not known yet (`events_after_as_of`).
5. **Cohorts.** A user belongs to the ISO week (UTC, Monday–Sunday) of the first `trial_started`.
   A cohort is **mature** when `as_of >= Monday after its week + 7 days` (the 00:00Z boundary),
   so every user in it has had 7 full days. Only mature cohorts enter the main metric; immature
   users are shown in their own cohort row and in `immature_users`, with rate `null`, never 0.
6. **Zero denominator.** No eligible user gives `status: "no_eligible_sample"`, `reason:
   "zero_denominator"`, `denominator: 0`, `rate: null` and exit 0. The report never prints 0 %.
7. **Unknown attribution.** `channel = "unknown"` is its own row in `metric.by_channel`, its own
   row in `channels` and its own `unknown_attribution` block; it is included in the all-channel
   total and never in `x` or `github`. A user who has no `trial_started` event is counted in
   `users_without_trial_start` and not in the denominator. A `reused` or `paid` event before
   `trial_started` is flagged in `causal_anomalies` and not counted.
8. **Opt-out.** An `opt_out` event is user-level (not filtered by campaign version). Any event of
   that `anonymous_trial_id` strictly after the earliest `opt_out.occurred_at` is ignored
   (`after_opt_out_ignored`); events before it stay. If the user had no event before the opt-out,
   the whole user is ignored.
9. **Deletion tombstones.** A tombstone line `{schema, id_hash, deleted_at, events_removed, files}`
   with `id_hash` = first 16 hex characters of `sha256("sell06:" + anonymous_trial_id)`.
   `funnel.py report --tombstones` ignores every event whose id hashes to a tombstoned value
   (`tombstoned_ignored`), so a late-arriving copy of deleted data cannot re-enter the numbers.

## `harness.sell.funnel.impressions/v1`

| Field | Required | Rule |
|---|---|---|
| `schema` | yes | `harness.sell.funnel.impressions/v1` |
| `record_id` | yes | `imp-[a-z0-9][a-z0-9-]{2,63}`; a repeated `record_id` is dropped (first wins) and counted |
| `campaign_version` | yes | same pattern as events; other versions are excluded and counted |
| `channel` | yes | `x`, `github` or `unknown` |
| `period_start`, `period_end` | yes | `YYYY-MM-DD`, `period_start <= period_end` |
| `impressions` | yes | integer ≥ 0; summed per channel over the campaign version |
| `followers` | no | integer ≥ 0; absent means unknown. The report shows the latest `period_end` value per channel in `follower_count`, apart from every funnel stage |
| `source` | yes | non-empty string: where this aggregated number came from |

## Aggregate vs individual, follower count

- `channels.<ch>.impressions` comes only from `impressions.jsonl` (`source: "aggregated"`), or is
  `null` with `source: "unavailable"` when no record exists. It is never derived from events.
- `channels.<ch>.trial_started_users`, `eligible_users`, `first_qualified_task_accepted_users`,
  `reused_users`, `paid_evidence_users` come only from deduplicated events.
- `follower_count.by_channel` is a separate section with `listed_separately: true`; it is not a
  funnel stage and does not appear inside `metric`.

## Report (`harness.sell.funnel.report/v1`) top-level keys

`schema`, `generated_by`, `ok`, `as_of`, `campaign_version`, `inputs`, `metric` (name, definition,
window_days, cohort, eligibility, includes_unknown, unknown_listed_separately, status, reason,
numerator, denominator, rate, rate_percent, sample_size, eligible_sample_size, immature_users,
human_minutes, reuse, paid_evidence, by_channel), `channels`, `unknown_attribution`,
`follower_count`, `cohorts`, `data_quality`.
