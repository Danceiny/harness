# SELL-06 funnel report

- as_of: 2026-12-21T12:00:00Z
- campaign_version: sell06-2026-w48
- status: ok
- inputs: individual events experiments/sell-06/samples/events.jsonl; aggregated impressions experiments/sell-06/samples/impressions.jsonl; tombstones none

## Main metric

> among deduplicated users who started a trial in the same ISO week (UTC) and whose cohort has completed the 7-day observation window by as_of, the share who completed a first qualified real task within 7 days of trial start.

| Population | Numerator | Denominator | Rate | Sample size | Eligible | Immature | Human minutes | Reuse | Paid evidence |
|---|---|---|---|---|---|---|---|---|---|
| all channels | 32 | 85 | 37.65% (0.3765) | 102 | 85 | 17 | known 32 / unknown 0, total 793, mean 24.78, median 23.5 | 24 users / 50 events | 3 users / 3 records / 58.0 USD (1 records without amount) |
| x | 12 | 48 | 25.00% (0.25) | 57 | 48 | 9 | known 12 / unknown 0, total 387, mean 32.25, median 29.0 | 4 users / 4 events | 0 users / 0 records / 0.0 USD |
| github | 18 | 31 | 58.06% (0.5806) | 38 | 31 | 7 | known 18 / unknown 0, total 370, mean 20.56, median 20.0 | 18 users / 44 events | 3 users / 3 records / 58.0 USD (1 records without amount) |
| unknown (listed separately) | 2 | 6 | 33.33% (0.3333) | 7 | 6 | 1 | known 2 / unknown 0, total 36, mean 18.0, median 18.0 | 2 users / 2 events | 0 users / 0 records / 0.0 USD |

## Funnel by channel

Impressions are aggregated records (kept apart from individual events); trial_started, eligible, accepted, reused and paid are deduplicated individual events.

| Channel | Impressions (aggregated) | Trial started (dedup users) | Eligible (mature cohorts) | First qualified task <=7d | Reused | Paid evidence | Impressions->trial | Eligible->qualified |
|---|---|---|---|---|---|---|---|---|
| x | 48000 (2 records) | 57 | 48 | 12 | 4 | 0 | 0.12% | 25.00% |
| github | 3200 (2 records) | 38 | 31 | 18 | 18 | 3 | 1.19% | 58.06% |
| unknown | 2400 (1 records) | 7 | 6 | 2 | 2 | 0 | 0.29% | 33.33% |

## Cohorts (ISO week of first trial start, UTC)

| Cohort | Week | Mature | Eligible at | Trial started | Eligible | Qualified | Rate | x | github | unknown |
|---|---|---|---|---|---|---|---|---|---|---|
| 2026-W48 | 2026-11-23..2026-11-29 | yes | 2026-12-07T00:00:00Z | 35 | 35 | 13 | 37.14% | 5/20 | 7/12 | 1/3 |
| 2026-W49 | 2026-11-30..2026-12-06 | yes | 2026-12-14T00:00:00Z | 28 | 28 | 11 | 39.29% | 4/16 | 6/10 | 1/2 |
| 2026-W50 | 2026-12-07..2026-12-13 | yes | 2026-12-21T00:00:00Z | 22 | 22 | 8 | 36.36% | 3/12 | 5/9 | 0/1 |
| 2026-W51 | 2026-12-14..2026-12-20 | no | 2026-12-28T00:00:00Z | 15 | 0 | 0 | n/a | 8 started (immature) | 6 started (immature) | 1 started (immature) |
| 2026-W52 | 2026-12-21..2026-12-27 | no | 2027-01-04T00:00:00Z | 2 | 0 | 0 | n/a | 1 started (immature) | 1 started (immature) | 0 started (immature) |

## Follower count (listed separately)

| Channel | Followers |
|---|---|
| x | 1265 |
| github | 410 |
| unknown | unknown |

audience size from aggregated records (latest period_end per channel); not a funnel stage and not part of the main metric.

## Unknown attribution (listed separately)

- trial started users: 7, eligible users: 6, first qualified task accepted users: 2, events: 13, impressions: 2400
- events with explicit channel=unknown are reported here and in the unknown row only; they are never merged into x or github.

## Data quality

- events_read: 224
- unique_events: 222
- duplicate_event_ids: 2
- duplicate_events_dropped: 2
- conflicting_duplicate_event_ids: 0
- events_after_as_of: 1
- other_campaign_events: 0
- tombstoned_ignored: 0
- after_opt_out_ignored: 2
- opt_out_users: 2
- events_without_trial_start: 0
- users_without_trial_start: 0
- duplicate_trial_starts_merged: 0
- duplicate_acceptances_merged: 1
- unqualified_task_accepted: 16
- qualified_after_window: 1
- input_order: out_of_order
- impressions_records_read: 6
- duplicate_impression_record_ids: 1
- duplicate_impression_records_dropped: 1
- conflicting_duplicate_impression_records: 0
- other_campaign_impressions: 0
- tombstones_read: 0
- causal_anomalies: 0
- event_sources: synthetic: sell-06 sample generator (make_sample.py)
- impression_sources: synthetic: direct or unattributed visits; follower count unknown, synthetic: github repository views and stargazers, synthetic: x post impressions and follower count

## Data provenance

Sources are listed so synthetic fixtures and authorized imports are never mixed. All committed files under `experiments/sell-06/samples/` are synthetic; no real user, impression or follower count is included.

