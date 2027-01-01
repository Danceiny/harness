# Follow-up counters

[简体中文](telemetry-followup.zh-CN.md)

These counters describe local operations and trusted adapter reports. They cannot establish that an answer was useful or that someone read it. See [host acceptance](followup-hosts.md) for the separate end-to-end measurements.

## Local evidence

Requests and stream frames use the same measurement points. A single stream can contain many lookups. The prompt hook measures only lookups that reach a bound item. Unrelated prompts and missing session bindings do not contribute hook misses.

| Counter | Observation |
| --- | --- |
| `l1_hit`, `l1_miss` | Session lookup, including a hook that follows a session binding |
| `l2_hit`, `l2_miss` | Explicit task or answer lookup |
| `l3_hit`, `l3_miss` | Project fact lookup |
| `lookup_error` | Lookup rejected or invalid cache content |
| `superseded` | The selected evidence differs from the current head or the head cannot be read |
| `bind_ok`, `bind_error` | Successful and failed attempts to bind an answer |

For each level, divide hits by hits plus misses. A miss includes an unreadable file. Show an empty denominator as unavailable. A historical hit can be superseded and never verifies current status.

Each lookup contributes to one duration bucket. New clients distinguish reads up to 1 ms and 5 ms. Original grants retain the combined 10 ms band. The inclusive upper bounds for `lookup_le_10ms`, `lookup_le_100ms`, `lookup_le_1s`, `lookup_le_2s`, `lookup_le_3s` and `lookup_le_5s` are 10 ms, 100 ms, 1 s, 2 s, 3 s and 5 s. Longer reads use `lookup_gt_5s`. These are local read durations across all levels, including failed reads. A percentile is only known to its bucket. Model generation, host display and background refresh are outside this timer.

## Background work

The worker counts persisted transitions after releasing its outbox lock. A duplicate enqueue or a late adapter reply for a superseded claim contributes no new transition.

| Counter | Observation |
| --- | --- |
| `queued` | New outbox job, identified locally by route and revision. Incoming staged files count only on import. |
| `accepted` | Adapter acknowledged the delivery. Repeated polls reporting acceptance do not increment it. |
| `shown` | Adapter confirmed display, possibly without a preceding acceptance. |
| `merged` | One revision was retired by local consolidation or an adapter merge. |
| `denied` | Adapter refused verification or delivery. |
| `offline` | Delivery reported offline or the receipt was absent. |
| `verify_retry`, `receipt_retry` | Verification or receipt remains unresolved and another check is due. |

A retry after an absent receipt can lead to a fresh acceptance. A display seen today can belong to a job queued yesterday. Do not sum accepted and shown, subtract one from the other to infer missing deliveries, or divide independent daily totals to infer cohort success. Validate a delivery rate with matched, bounded observations in a host test. No question, session, route, claim, source, exception text or evidence identifier is passed to the counters.
