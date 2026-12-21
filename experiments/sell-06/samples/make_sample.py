#!/usr/bin/env python3
"""Generate the SELL-06 synthetic sample (issue #37). Synthetic only: every record is
made up by this script; no real person, account, impression or follower count is used.

Writes into this directory (or --out DIR):
  events.jsonl       individual events, schema harness.sell.funnel.event/v1
  impressions.jsonl  aggregated impressions + follower counts, schema harness.sell.funnel.impressions/v1

Deterministic: same input -> byte-identical files. The committed sample is the output
of running this script with no arguments:

    python3 experiments/sell-06/samples/make_sample.py

Design of the sample (see ../README.md for the numbers):
  * campaign_version sell06-2026-w48; as_of 2026-12-21T12:00:00Z
  * channels: x, github, unknown (unknown attribution listed separately)
  * cohorts by ISO week of trial start: W48, W49, W50 mature; W51, W52 immature
  * github converts far better than x (the drop-off difference the report shows)
  * x has one late (day 8) acceptance, unqualified attempts, fewer reuse events and no paid evidence
  * github has verbatim duplicate events, a double-reported acceptance, reuse and paid evidence
    (one paid record without an amount: unknown, never 0)
  * one opt-out user with a later event ignored; one opt-out before a delayed trial_started event
  * one event after as_of (not yet known at the replay time)
  * one verbatim duplicate aggregated impression record (deduplicated, not double counted)
  * the events file is written in a fixed shuffled order (out of order on purpose)
"""

import argparse
import json
import os
import random
from datetime import date, datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMA_EVENT = "harness.sell.funnel.event/v1"
SCHEMA_IMP = "harness.sell.funnel.impressions/v1"
CAMPAIGN = "sell06-2026-w48"
AS_OF = datetime(2026, 12, 21, 12, 0, 0, tzinfo=timezone.utc)

# (channel, trial starts, qualified within 7 days) per cohort week start.
COHORTS = [
    (date(2026, 11, 23), {"x": (20, 5), "github": (12, 7), "unknown": (3, 1)}),
    (date(2026, 11, 30), {"x": (16, 4), "github": (10, 6), "unknown": (2, 1)}),
    (date(2026, 12, 7), {"x": (12, 3), "github": (9, 5), "unknown": (1, 0)}),
    (date(2026, 12, 14), {"x": (8, 2), "github": (6, 3), "unknown": (1, 0)}),
    (date(2026, 12, 21), {"x": (1, 0), "github": (1, 0), "unknown": (0, 0)}),
]

CHANNEL_CODE = {"x": "x", "github": "gh", "unknown": "unk"}


def ts(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def build():
    events = []
    counter = [0]

    def add(event_type, anon, channel, occurred, **extra):
        counter[0] += 1
        record = {
            "schema": SCHEMA_EVENT,
            "event_id": "ev-%s-%04d" % (CAMPAIGN, counter[0]),
            "campaign_version": CAMPAIGN,
            "channel": channel,
            "anonymous_trial_id": anon,
            "occurred_at": ts(occurred),
            "event_type": event_type,
            "source": "synthetic: sell-06 sample generator (make_sample.py)",
        }
        record.update(extra)
        events.append(record)
        return record

    first_acceptance = {}
    for week_index, (week_start, channels) in enumerate(COHORTS):
        for channel in ("x", "github", "unknown"):
            starts, qualified_count = channels[channel]
            for i in range(starts):
                anon = "at-%s-w%d-%02d" % (CHANNEL_CODE[channel], 48 + week_index, i + 1)
                # Spread trial starts over the week (Mon-Sun), 08:00-19:59 UTC.
                start = datetime.combine(week_start, datetime.min.time(), tzinfo=timezone.utc) + timedelta(
                    days=i % 7, hours=8 + (i * 3) % 12, minutes=(i * 7) % 60
                )
                add("trial_started", anon, channel, start)
                qualified = i < qualified_count

                # An attempt that was not accepted (not counted as a qualified task).
                if not qualified and i % 4 == 1 and anon != "at-x-w48-19":
                    add("task_accepted", anon, channel, start + timedelta(days=1, hours=2), qualified=False,
                        human_minutes=5 + (i % 5))

                if qualified:
                    # Within-window qualified acceptance: day 1-4 after trial start.
                    accepted = start + timedelta(days=1 + (i % 4), hours=(i * 5) % 8, minutes=(i * 11) % 60)
                    minutes = (10 + (i * 7) % 22) if channel == "github" else (18 + (i * 11) % 38)
                    first_acceptance[anon] = add("task_accepted", anon, channel, accepted, qualified=True,
                                                 human_minutes=minutes)
                    # Reuse after the first qualified acceptance.
                    reuse_count = 0
                    if channel == "github":
                        reuse_count = 2 + (i % 2)
                    elif channel == "x":
                        reuse_count = 1 if i in (1, 4) else 0
                    elif channel == "unknown":
                        reuse_count = 1
                    for r in range(reuse_count):
                        moment = accepted + timedelta(days=1 + r, hours=1 + r)
                        if moment > AS_OF:
                            continue
                        add("reused", anon, channel, moment, note="second task on the same trial")
                    # Paid evidence: github only; one record has no amount (unknown, never 0).
                    if anon == "at-gh-w48-02":
                        add("paid", anon, channel, accepted + timedelta(days=2), evidence_ref="synthetic-invoice-0001",
                            amount_usd=29.0)
                    elif anon == "at-gh-w49-01":
                        add("paid", anon, channel, accepted + timedelta(days=1), evidence_ref="synthetic-invoice-0002",
                            amount_usd=29.0)
                    elif anon == "at-gh-w50-01":
                        add("paid", anon, channel, accepted + timedelta(days=1), evidence_ref="synthetic-invoice-0003")
                else:
                    # A qualified acceptance that arrives after the 7-day window: not in the numerator.
                    if anon == "at-x-w48-19":
                        add("task_accepted", anon, channel, start + timedelta(days=8, hours=3), qualified=True,
                            human_minutes=40)

    # 1. Verbatim duplicate of one trial_started and one task_accepted event (same event id, same content).
    start_gh = next(e for e in events if e["anonymous_trial_id"] == "at-gh-w48-01" and e["event_type"] == "trial_started")
    events.append(dict(start_gh))
    events.append(dict(first_acceptance["at-gh-w48-03"]))

    # 2. A second accepted event with its own event id for the same first acceptance (double-reported).
    first_gh = first_acceptance["at-gh-w49-02"]
    accepted_at = datetime.fromisoformat(first_gh["occurred_at"].replace("Z", "+00:00"))
    add("task_accepted", "at-gh-w49-02", "github", accepted_at + timedelta(minutes=4), qualified=True,
        human_minutes=first_gh["human_minutes"], note="reported again by the checker")

    # 3. Collection opt-out after the trial started: a later reuse event of that user is ignored.
    start = next(e["occurred_at"] for e in events if e["anonymous_trial_id"] == "at-x-w50-03" and e["event_type"] == "trial_started")
    start_dt = datetime.fromisoformat(start.replace("Z", "+00:00"))
    add("opt_out", "at-x-w50-03", "x", start_dt + timedelta(days=5, hours=4), reason="synthetic opt-out request")
    add("reused", "at-x-w50-03", "x", start_dt + timedelta(days=6), note="arrived after opt-out: must be ignored")

    # 4. Opt-out before a delayed trial_started event: the whole user is ignored.
    add("opt_out", "at-x-w52-optout", "x", datetime(2026, 12, 21, 9, 30, tzinfo=timezone.utc), reason="synthetic opt-out request")
    add("trial_started", "at-x-w52-optout", "x", datetime(2026, 12, 21, 11, 0, tzinfo=timezone.utc))

    # 5. One event after as_of: not yet known at as_of 2026-12-21T12:00:00Z.
    add("reused", "at-gh-w52-01", "github", datetime(2026, 12, 21, 13, 0, tzinfo=timezone.utc), note="after as_of")

    # Fixed shuffle so the file is out of order on purpose (same seed -> same order).
    order = list(events)
    random.Random(37).shuffle(order)
    return order


def impressions():
    rows = [
        {"schema": SCHEMA_IMP, "record_id": "imp-x-20261123-w48a", "campaign_version": CAMPAIGN, "channel": "x",
         "period_start": "2026-11-23", "period_end": "2026-11-29", "impressions": 18000, "followers": 1200,
         "source": "synthetic: x post impressions and follower count"},
        {"schema": SCHEMA_IMP, "record_id": "imp-x-20261130-w48b", "campaign_version": CAMPAIGN, "channel": "x",
         "period_start": "2026-11-30", "period_end": "2026-12-20", "impressions": 30000, "followers": 1265,
         "source": "synthetic: x post impressions and follower count"},
        {"schema": SCHEMA_IMP, "record_id": "imp-gh-20261123-w48a", "campaign_version": CAMPAIGN, "channel": "github",
         "period_start": "2026-11-23", "period_end": "2026-12-06", "impressions": 1400, "followers": 402,
         "source": "synthetic: github repository views and stargazers"},
        {"schema": SCHEMA_IMP, "record_id": "imp-gh-20261123-w48a", "campaign_version": CAMPAIGN, "channel": "github",
         "period_start": "2026-11-23", "period_end": "2026-12-06", "impressions": 1400, "followers": 402,
         "source": "synthetic: github repository views and stargazers"},
        {"schema": SCHEMA_IMP, "record_id": "imp-gh-20261207-w48b", "campaign_version": CAMPAIGN, "channel": "github",
         "period_start": "2026-12-07", "period_end": "2026-12-20", "impressions": 1800, "followers": 410,
         "source": "synthetic: github repository views and stargazers"},
        {"schema": SCHEMA_IMP, "record_id": "imp-unknown-20261123-w48", "campaign_version": CAMPAIGN, "channel": "unknown",
         "period_start": "2026-11-23", "period_end": "2026-12-20", "impressions": 2400,
         "source": "synthetic: direct or unattributed visits; follower count unknown"},
    ]
    return rows


def write_lines(path, records):
    text = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in records)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)


def main():
    parser = argparse.ArgumentParser(description="generate the SELL-06 synthetic sample")
    parser.add_argument("--out", default=HERE, help="directory to write events.jsonl and impressions.jsonl into")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    write_lines(os.path.join(args.out, "events.jsonl"), build())
    write_lines(os.path.join(args.out, "impressions.jsonl"), impressions())
    print("wrote %s and %s" % (os.path.join(args.out, "events.jsonl"), os.path.join(args.out, "impressions.jsonl")))


if __name__ == "__main__":
    main()
