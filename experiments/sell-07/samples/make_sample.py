#!/usr/bin/env python3
"""Generate the SELL-07 synthetic pilot sample (issue #38). Synthetic only: every record is
made up by this script; no real person, account, impression or follower count is used.

Writes into this directory (or --out DIR):
  round-a/events.jsonl       variant A-coordination-cost, campaign sell07-2026-w48-a
  round-a/impressions.jsonl  aggregated impressions for arm A
  round-b/events.jsonl       variant B-locate-the-wait, campaign sell07-2026-w48-b
  round-b/impressions.jsonl  aggregated impressions for arm B
  next-round/events.jsonl    rehearsal of the next round on variant B, campaign sell07-2026-w51-b
  next-round/impressions.jsonl
  next-round/round.json      the next-round input that `feedback.py remeasure` reads

Deterministic: same input -> byte-identical files. The committed sample is the output of
running this script with no arguments:

    python3 experiments/sell-07/samples/make_sample.py

Design of the dry-run sample (see ../README.md for the numbers):
  * fixed audience, channel github, harness 0.2.0, trial action sh experiments/sell-05/try.sh
    -> sell05-try-ok; the two arms differ only in positioning variant and campaign version;
  * as_of 2026-12-21T12:00:00Z; cohorts W48, W49, W50 mature; W51 immature (not counted);
  * arm A (A-coordination-cost): 42 eligible, 21 qualified (50.00%), 4 unqualified attempts
    -> delivery failure rate 16%, demand signal;
  * arm B (B-locate-the-wait): 40 eligible, 0 qualified, 18 unqualified attempts
    -> delivery failure rate 100%, real delivery failure (a candidate for #25);
  * no paid events anywhere: a trial is not a purchase; paid evidence stays 0 and is not
    treated as validation;
  * next-round rehearsal on variant B (as_of 2026-12-28T12:00:00Z, cohort W51 mature):
    40 eligible, 12 qualified (30.00%), 4 unqualified attempts -> +30.00 pp vs the 0.00%
    baseline, at or above the frozen 10 pp minimum meaningful difference -> keep.
"""

import argparse
import json
import os
import random
from datetime import date, datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMA_EVENT = "harness.sell.funnel.event/v1"
SCHEMA_IMP = "harness.sell.funnel.impressions/v1"
SCHEMA_ROUND = "harness.sell.feedback.round/v1"

AUDIENCE = (
    "tech leads of small teams (2-5 engineers) running 2-4 coding agents in parallel "
    "worktrees on one repository (SELL-05 positioning v1 hypothesis)"
)
FIXED = {
    "audience": AUDIENCE,
    "channel": "github",
    "harness_version": "0.2.0",
    "trial_action": "sh experiments/sell-05/try.sh",
    "expected_output": "sell05-try-ok",
}
SOURCE_EVENT = "synthetic: sell-07 sample generator (make_sample.py)"

# (week_start, trial starts, qualified within 7 days, unqualified attempts, immature only)
ROUND_A = [
    (date(2026, 11, 23), 16, 8, 2, False),
    (date(2026, 11, 30), 14, 7, 1, False),
    (date(2026, 12, 7), 12, 6, 1, False),
    (date(2026, 12, 14), 6, 0, 0, True),
]
ROUND_B = [
    (date(2026, 11, 23), 15, 0, 7, False),
    (date(2026, 11, 30), 13, 0, 6, False),
    (date(2026, 12, 7), 12, 0, 5, False),
    (date(2026, 12, 14), 5, 0, 0, True),
]
NEXT_ROUND_B = [
    (date(2026, 12, 14), 40, 12, 4, False),
    (date(2026, 12, 21), 4, 0, 0, True),
]


def ts(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def build_arm(campaign, code, plan):
    events = []
    counter = [0]

    def add(event_type, anon, occurred, **extra):
        counter[0] += 1
        record = {
            "schema": SCHEMA_EVENT,
            "event_id": "ev-%s-%04d" % (campaign, counter[0]),
            "campaign_version": campaign,
            "channel": "github",
            "anonymous_trial_id": anon,
            "occurred_at": ts(occurred),
            "event_type": event_type,
            "source": SOURCE_EVENT,
        }
        record.update(extra)
        events.append(record)
        return record

    for week_index, (week_start, starts, qualified_count, unqualified_count, immature) in enumerate(plan):
        for i in range(starts):
            anon = "at-%s-w%d-%02d" % (code, week_index + 1, i + 1)
            start = datetime.combine(week_start, datetime.min.time(), tzinfo=timezone.utc) + timedelta(
                days=i % 7, hours=8 + (i * 3) % 12, minutes=(i * 7) % 60
            )
            add("trial_started", anon, start)
            if immature:
                continue
            if i < qualified_count:
                accepted = start + timedelta(days=1 + (i % 4), hours=(i * 5) % 8, minutes=(i * 11) % 60)
                add("task_accepted", anon, accepted, qualified=True, human_minutes=10 + (i * 7) % 22)
                if i % 3 == 0:
                    add("reused", anon, accepted + timedelta(days=1, hours=2), note="second task on the same trial")
            elif i < qualified_count + unqualified_count:
                add("task_accepted", anon, start + timedelta(days=1, hours=2), qualified=False,
                    human_minutes=5 + (i % 5))

    order = list(events)
    random.Random(7).shuffle(order)
    return order


def build_impressions(campaign, channel, total, followers, prefix):
    half = total // 2
    return [
        {"schema": SCHEMA_IMP, "record_id": "imp-%s-20261123-a" % prefix, "campaign_version": campaign,
         "channel": channel, "period_start": "2026-11-23", "period_end": "2026-12-06",
         "impressions": half, "followers": followers - 10, "source": SOURCE_EVENT},
        {"schema": SCHEMA_IMP, "record_id": "imp-%s-20261207-b" % prefix, "campaign_version": campaign,
         "channel": channel, "period_start": "2026-12-07", "period_end": "2026-12-20",
         "impressions": total - half, "followers": followers, "source": SOURCE_EVENT},
    ]


def round_doc():
    return {
        "schema": SCHEMA_ROUND,
        "round_id": "sell07-dry-run-r1",
        "issue": "Danceiny/harness#38",
        "opportunity_id": "opp-parallel-verify-wait",
        "provenance": "synthetic",
        "as_of": "2026-12-21T12:00:00Z",
        "fixed": dict(FIXED),
        "arms": [
            {
                "variant": "A-coordination-cost",
                "campaign_version": "sell07-2026-w48-a",
                "events": "round-a/events.jsonl",
                "impressions": "round-a/impressions.jsonl",
                "signals": {"restatement": None, "trial_runs": None},
            },
            {
                "variant": "B-locate-the-wait",
                "campaign_version": "sell07-2026-w48-b",
                "events": "round-b/events.jsonl",
                "impressions": "round-b/impressions.jsonl",
                "signals": {"restatement": None, "trial_runs": None},
            },
        ],
        "roles": {
            "seller_judgment": "Synthetic dry run: Seller reads the funnel report and judges where each arm stalls — A converts at 50.00% (21/42) so there is a demand signal; B converts 0/40 with 18 unqualified attempts, so B stalls at real delivery, not at the message or the launch.",
            "builder_response": {
                "decision": "accept",
                "note": "Builder accepts the engineering suggestion for B: a bounded experiment (1 worker-session) on first-qualified-delivery onboarding for variant B, to be filed in the #25 research queue; A keeps its variant for a next-round re-measurement with no schedule change.",
            },
            "rsi_check": {
                "verdict": "confirmed",
                "note": "RSI re-ran funnel.py on both arms and feedback.py check-freeze: sources are synthetic only, mature cohorts only are counted (W51 immature: 6 in A, 5 in B), no paid events exist and no trial is treated as a purchase.",
            },
        },
        "note": "Synthetic dry-run round: two positioning variants compared with fixed audience, channel (github), harness version (0.2.0) and trial action (sh experiments/sell-05/try.sh -> sell05-try-ok). Not real traffic; not market validation.",
    }


def next_round_doc():
    return {
        "schema": SCHEMA_ROUND,
        "round_id": "sell07-dry-run-r2",
        "issue": "Danceiny/harness#38",
        "opportunity_id": "opp-parallel-verify-wait",
        "provenance": "synthetic",
        "as_of": "2026-12-28T12:00:00Z",
        "fixed": dict(FIXED),
        "arms": [
            {
                "variant": "B-locate-the-wait",
                "campaign_version": "sell07-2026-w51-b",
                "events": "events.jsonl",
                "impressions": "impressions.jsonl",
                "signals": {
                    "restatement": None,
                    "trial_runs": {"started": 20, "reached_expected_output": 20, "failed": []},
                },
            }
        ],
        "note": "Synthetic rehearsal of the next-round re-measurement path only; not real traffic, not market validation.",
    }


def write_lines(path, records):
    text = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in records)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)


def write_json(path, doc):
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description="generate the SELL-07 synthetic pilot sample")
    parser.add_argument("--out", default=HERE, help="directory to write the sample under")
    args = parser.parse_args()
    out = args.out
    for sub in ("round-a", "round-b", "next-round"):
        os.makedirs(os.path.join(out, sub), exist_ok=True)
    write_lines(os.path.join(out, "round-a", "events.jsonl"), build_arm("sell07-2026-w48-a", "a", ROUND_A))
    write_lines(os.path.join(out, "round-a", "impressions.jsonl"),
                build_impressions("sell07-2026-w48-a", "github", 2400, 410, "sell07-a"))
    write_lines(os.path.join(out, "round-b", "events.jsonl"), build_arm("sell07-2026-w48-b", "b", ROUND_B))
    write_lines(os.path.join(out, "round-b", "impressions.jsonl"),
                build_impressions("sell07-2026-w48-b", "github", 2600, 410, "sell07-b"))
    write_lines(os.path.join(out, "next-round", "events.jsonl"),
                build_arm("sell07-2026-w51-b", "nb", NEXT_ROUND_B))
    write_lines(os.path.join(out, "next-round", "impressions.jsonl"),
                build_impressions("sell07-2026-w51-b", "github", 2600, 412, "sell07-nb"))
    write_json(os.path.join(out, "round.json"), round_doc())
    write_json(os.path.join(out, "next-round", "round.json"), next_round_doc())
    print("wrote SELL-07 synthetic samples under %s" % out)


if __name__ == "__main__":
    main()
