#!/usr/bin/env python3
"""Generate the SELL-08 trial-window samples (issue #89). Synthetic only: every record is
made up by this script; no real customer, account, payment or telemetry is used.

Reuses SELL-07 (`experiments/sell-07/FREEZE.json`) and SELL-04 (`experiments/sell-04/opportunity.json`):
one opportunity id (`opp-parallel-verify-wait`), the same audience, the same `github` channel and the
same trial action `sh experiments/sell-05/try.sh` -> `sell05-try-ok`. No second funnel is invented.

Writes into this directory (or --out DIR):
  requests/<sample>.json  the replayable input: `need` (problem evidence, prep and re-verify minutes,
                          what is lost if the window is missed, the smallest alternative action, the
                          owner, upstream change, demand evidence; first qualified delivery / reuse /
                          payment in separate blocks with unknown money as {"unknown": "<why>"}) and
                          `observation_window` (start, end, timezone, next_window_start).
                          The two `same-need-*` samples share `need` byte for byte and differ only
                          in `observation_window`.
  outcomes/<sample>.json  what the trial team reported when a window closed: missed / on_time /
                          unknown, plus the next window start. `trial_window.py close` turns this
                          into the outcome record (expected vs actual loss, before/after schedule).
  schedule.json           the replay expectations docs and tests assert against.

Deterministic: same input -> byte-identical files. The committed sample is the output of running
this script with no arguments:

    python3 experiments/sell-08/samples/make_sample.py

Sample map (see ../README.md):
  same-need-slack   room on the calendar (window closes after the next review) and a verifiable
                    upstream change already on main -> defer the full build; heavy feature waits
  same-need-urgent  the SAME need with only the window moved before the next review -> re-evaluate
                    now and schedule the reversible small trial; heavy feature still waits
  counter-message   the user did not understand -> change the explanation first
  counter-no-demand demand evidence absent -> stop expanding; interactions are never revenue
  counter-builder   only a reproducible blocker on real delivery is handed to Builder
  outcomes/*        three closed windows: missed (the loss is what the input said), on_time, unknown
"""

import argparse
import json
import os
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))

SCHEMA_REQUEST = "harness.sell.trial-window.request/v1"
SCHEMA_OUTCOME = "harness.sell.trial-window.outcome/v1"
SCHEMA_SCHEDULE = "harness.sell.trial-window.schedule/v1"

# Reused from SELL-07 FREEZE.json (fixed_design) — never re-invented here.
OPPORTUNITY_ID = "opp-parallel-verify-wait"
AUDIENCE = (
    "tech leads of small teams (2-5 engineers) running 2-4 coding agents in parallel "
    "worktrees on one repository (SELL-05 positioning v1 hypothesis)"
)
CHANNEL = "github"
HARNESS_VERSION = "0.2.0"
TRIAL_ACTION = "sh experiments/sell-05/try.sh"
EXPECTED_OUTPUT = "sell05-try-ok"

PROVENANCE = "synthetic: sell-08 sample generator (make_sample.py)"
TIMEZONE = "Asia/Shanghai"

# The next team review (the #14 weekly rhythm, Mondays 09:00 +08:00).
NEXT_REVIEW_AT = "2026-12-28T09:00:00+08:00"
AS_OF = "2026-12-22T12:00:00+08:00"

# Upstream verifiable change already on main (RSI-006, #18): private golden seat roots.
# The check is git-verifiable: the function exists at the commit and is an ancestor of HEAD.
UPSTREAM_CHANGE = {
    "name": "private golden seat roots (RSI-006 / #18)",
    "commit": "4c53daedb073a19c554819a4e77f5448e9fa80f0",
    "path": "rust/tests/support/mod.rs",
    "symbol": "fn private_seat_root",
    "evidence": [
        "git merge-base --is-ancestor 4c53daedb073a19c554819a4e77f5448e9fa80f0 HEAD",
        "git show 4c53daedb073a19c554819a4e77f5448e9fa80f0:rust/tests/support/mod.rs | grep -n 'fn private_seat_root'",
    ],
    "checked_at": "2026-12-22",
    "source": "experiments/rsi-006/README.md",
}

# Unknown amounts are {"unknown": "<why>"} — never 0.
UNKNOWN_MONEY = {
    "unknown": "no signed quote or invoice exists in the synthetic record; a price is a hypothesis, not evidence"
}
UNKNOWN_PAYMENT_MINUTES = {"unknown": "no payment has happened; its waiting loss is not observed yet"}


def ts(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def minutes_between(later, earlier):
    return int((ts(later) - ts(earlier)).total_seconds() // 60)


def base_need():
    """One need: a trial team says the parallel-verify wait blocks their first qualified delivery.
    The slack and urgent samples share this block byte for byte; only the window differs."""
    return {
        "opportunity_id": OPPORTUNITY_ID,
        "audience": AUDIENCE,
        "channel": CHANNEL,
        "harness_version": HARNESS_VERSION,
        "trial_action": TRIAL_ACTION,
        "expected_output": EXPECTED_OUTPUT,
        "problem_evidence": [
            {
                "ref": "Danceiny/harness#9",
                "kind": "issue",
                "quote": "Local multiple worktrees and sessions running make verify in parallel stall each other.",
                "strength": "single_source_unverified",
            },
            {
                "ref": "experiments/sell-03/results/observation.json#/lanes/2/lock_wait_s",
                "kind": "observation",
                "value": 689,
                "note": "one lane waited 689 s (11m29s) for the machine lock during a passive observation",
                "strength": "passive_n1",
            },
            {
                "ref": "experiments/rsi-006/results/full-gate-metrics.json#/answers/m1_wait_minutes",
                "kind": "measurement",
                "value": 5.061,
                "note": "serial mean wait minutes per qualified delivery (median 4.893, n=6); concurrent mean 0.001",
                "strength": "controlled_n3_per_mode",
            },
        ],
        "prep_minutes": 30,
        "verify_minutes": 20,
        "rollback_minutes": 0,
        "prep_note": "prep = build the smallest reversible trial + hand-off; verify = independent re-check when the window closes; rollback = margin kept before the window end",
        "loses_if_missed": {
            "items": [
                "the trial team's one agreed trial week is spent; the next trial window is later than the window end",
                "the 689 s machine-lock wait observed in experiments/sell-03/results/observation.json stays in each qualified delivery",
                "first qualified delivery, reuse and payment each slip separately; none is counted as the other",
            ],
            "note": "the expected waiting loss in minutes is computed from the window and next_window_start, never guessed",
        },
        "minor_alternative": {
            "action": "run the one reversible trial in the window (sh experiments/sell-05/try.sh -> sell05-try-ok), keep the full build scheduled to wait",
            "rollback": "discard the scratch trial directory; nothing in the repository or the harness home changes",
            "minutes": 15,
        },
        "owner": {
            "accountable": "Seller (trial window) for the schedule decision",
            "builder": "Builder owns any engineering change to the parallel verify path",
            "rsi": "RSI keeps the queue entry and checks the next schedule",
            "decides": "owner decides invest, stop or change direction at the weekly review of this opportunity",
        },
        "next_review_at": NEXT_REVIEW_AT,
        # Deferral clock compatible with issue #88 (RSI-014, not merged yet): the fields #88 asks
        # for — org, candidate id, hypothesis version, owner, start, what we wait for, an observable
        # trigger, next review, wait deadline, review and cost caps, fallback. Times carry offsets.
        "deferral": {
            "org": "harness",
            "candidate_id": "Q-aefc97d3",
            "hypothesis_version": "1",
            "owner": "Seller (trial window)",
            "wait_kind": "strategic_wait",
            "started_at": AS_OF,
            "waiting_for": "the trial team's window to open and the upstream private-seat change to stay on main",
            "trigger": "The upstream private-seat change leaves main, a new AGENTS.md or verification change lands, or the trial window moves earlier than 2026-12-28T09:00:00+08:00.",
            "next_review_at": NEXT_REVIEW_AT,
            "wait_deadline": "2027-01-08T17:10:00+08:00",
            "review_limit": 4,
            "reviews_used": 0,
            "cost_limit_minutes": 120,
            "cost_used_minutes": 0,
            "fallback": "Run the reversible trial inside the window and hand the window decision to the owner; stop waiting on the full build.",
        },
        "demand_evidence": {
            "status": "present",
            "eligible_users": 42,
            "qualified_deliveries": 21,
            "unqualified_attempts": 4,
            "note": "SELL-07 synthetic dry run, variant A-coordination-cost: 21/42 qualified deliveries (50.00%) with 4 unqualified attempts",
        },
        "restatement": None,
        "delivery_blocker": None,
        "upstream_change": UPSTREAM_CHANGE,
        "counts": {
            "first_qualified_delivery": {
                "status": "not_yet",
                "count": None,
                "note": "a first qualified real task by the trial team; tracked apart from reuse and payment; not observed before the window closes",
            },
            "reuse": {
                "status": "not_yet",
                "count": None,
                "note": "a second task on the same trial; never inferred from interaction counts",
            },
            "payment": {
                "status": "not_yet",
                "count": None,
                "amount": UNKNOWN_MONEY,
                "note": "a trial is not a purchase; no payment has happened and no amount is guessed",
            },
        },
        "interaction_counts": {
            "impressions": {"value": 3200, "source": "experiments/sell-07/samples/round-a/impressions.jsonl"},
            "note": "interaction counts are reported as interaction, never converted into revenue; they are not a demand proof",
        },
    }


def request_doc(sample_id, note, need, start, end, next_window_start):
    return {
        "schema": SCHEMA_REQUEST,
        "experiment": "SELL-08",
        "issue": "Danceiny/harness#89",
        "roadmap": "Danceiny/harness#14",
        "provenance": PROVENANCE,
        "sample_id": sample_id,
        "sample_note": note,
        "as_of": AS_OF,
        "need": need,
        "observation_window": {
            "start": start,
            "end": end,
            "timezone": TIMEZONE,
            "next_window_start": next_window_start,
            "note": "the window the trial team agreed to run; start < end and every timestamp carries its own offset",
        },
    }


def samples():
    base = base_need()
    slack = request_doc(
        "same-need-slack",
        "same need, room on the calendar: the window closes after the next review and a verifiable upstream change is already on main",
        json.loads(json.dumps(base)),
        "2027-01-04T09:00:00+08:00",
        "2027-01-08T18:00:00+08:00",
        "2027-02-01T09:00:00+08:00",
    )
    urgent = request_doc(
        "same-need-urgent",
        "same need, window moved before the next review: re-evaluate now, schedule the reversible trial or hand to the owner; the full build still waits",
        json.loads(json.dumps(base)),
        "2026-12-23T09:00:00+08:00",
        "2026-12-25T18:00:00+08:00",
        "2027-01-04T09:00:00+08:00",
    )

    message_need = json.loads(json.dumps(base))
    message_need["restatement"] = {
        "readers": 6,
        "restated_core_concept": 2,
        "recalled_trial_action": 1,
        "claim_leaks": 1,
        "note": "synthetic restatement test: 2/6 restated the core concept, 1/6 recalled the trial action, 1 claim leak",
    }
    message = request_doc(
        "counter-message",
        "counterexample: the reader did not understand the explanation -> rewrite the message before scheduling any build",
        message_need,
        "2027-01-04T09:00:00+08:00",
        "2027-01-08T18:00:00+08:00",
        "2027-02-01T09:00:00+08:00",
    )

    no_demand_need = json.loads(json.dumps(base))
    no_demand_need["demand_evidence"] = {
        "status": "absent",
        "eligible_users": 40,
        "qualified_deliveries": 0,
        "unqualified_attempts": 0,
        "note": "synthetic round: 40 eligible users, 0 qualified deliveries, 0 unqualified attempts",
    }
    no_demand = request_doc(
        "counter-no-demand",
        "counterexample: no demand evidence -> stop expanding; interaction counts are never revenue",
        no_demand_need,
        "2027-01-04T09:00:00+08:00",
        "2027-01-08T18:00:00+08:00",
        "2027-02-01T09:00:00+08:00",
    )

    builder_need = json.loads(json.dumps(base))
    builder_need["delivery_blocker"] = {
        "real_delivery_blocked": True,
        "reproducible": True,
        "command": "sh experiments/sell-05/try.sh",
        "observed": "the trial exits before sell05-try-ok with the same exit code on two consecutive runs",
        "reproduce": "sh experiments/sell-05/try.sh --root /tmp/sell08-builder-repro",
        "note": "a reproducible blocker on real delivery; an impression dip alone would not qualify",
    }
    builder = request_doc(
        "counter-builder",
        "counterexample: real delivery is blocked and the blocker reproduces -> hand the engineering problem to Builder",
        builder_need,
        "2027-01-04T09:00:00+08:00",
        "2027-01-08T18:00:00+08:00",
        "2027-02-01T09:00:00+08:00",
    )
    return [slack, urgent, message, no_demand, builder]


def outcomes():
    """What the trial team reported when a window closed (the raw observation only; the record with
    expected vs actual loss and before/after schedule is written by `trial_window.py close`)."""
    return [
        {
            "schema": SCHEMA_OUTCOME,
            "experiment": "SELL-08",
            "issue": "Danceiny/harness#89",
            "provenance": PROVENANCE,
            "sample_id": "same-need-urgent-missed",
            "request_sample_id": "same-need-urgent",
            "result": "missed",
            "observed_at": "2026-12-26T09:00:00+08:00",
            "next_window_start": "2027-01-04T09:00:00+08:00",
            "evidence": "no qualified delivery was recorded by the window end; no trial run happened in the window",
            "next_action": {
                "action": TRIAL_ACTION,
                "expected_output": EXPECTED_OUTPUT,
                "note": "the next round repeats the same trial action so the expected waiting loss is compared like for like",
            },
        },
        {
            "schema": SCHEMA_OUTCOME,
            "experiment": "SELL-08",
            "issue": "Danceiny/harness#89",
            "provenance": PROVENANCE,
            "sample_id": "same-need-slack-on-time",
            "request_sample_id": "same-need-slack",
            "result": "on_time",
            "observed_at": "2027-01-09T09:00:00+08:00",
            "next_window_start": "2027-02-01T09:00:00+08:00",
            "evidence": "the reversible trial ran in the window and printed sell05-try-ok; the full build stayed deferred",
            "next_action": {
                "action": TRIAL_ACTION,
                "expected_output": EXPECTED_OUTPUT,
                "note": "the next round repeats the same trial action and confirms the deferral cost nothing",
            },
        },
        {
            "schema": SCHEMA_OUTCOME,
            "experiment": "SELL-08",
            "issue": "Danceiny/harness#89",
            "provenance": PROVENANCE,
            "sample_id": "same-need-slack-unknown",
            "request_sample_id": "same-need-slack",
            "result": "unknown",
            "observed_at": "2027-01-09T09:00:00+08:00",
            "next_window_start": "2027-02-01T09:00:00+08:00",
            "evidence": {"unknown": "no record of whether the trial team ran the trial action in the window"},
            "next_action": {
                "action": TRIAL_ACTION,
                "expected_output": EXPECTED_OUTPUT,
                "note": "the next round repeats the same trial action to resolve the unknown instead of assuming it",
            },
        },
    ]


def schedule_doc():
    slack_window = ("2027-01-04T09:00:00+08:00", "2027-01-08T18:00:00+08:00", "2027-02-01T09:00:00+08:00")
    urgent_window = ("2026-12-23T09:00:00+08:00", "2026-12-25T18:00:00+08:00", "2027-01-04T09:00:00+08:00")
    return {
        "schema": SCHEMA_SCHEDULE,
        "experiment": "SELL-08",
        "issue": "Danceiny/harness#89",
        "opportunity_id": OPPORTUNITY_ID,
        "provenance": "synthetic",
        "as_of": AS_OF,
        "next_review_at": NEXT_REVIEW_AT,
        "reused_from": {
            "opportunity": "experiments/sell-04/opportunity.json",
            "feedback_loop": "experiments/sell-07/FREEZE.json",
            "timing_format": "experiments/rsi-013/timing.json",
            "trial_action": "experiments/sell-05/try.sh",
        },
        "expected_decisions": {
            "same-need-slack": "defer_full_build",
            "same-need-urgent": "schedule_small_trial",
            "counter-message": "change_the_explanation_first",
            "counter-no-demand": "stop_expansion",
            "counter-builder": "hand_to_builder",
        },
        "expected_queue": {
            "queued_once": True,
            "id": "Q-aefc97d3",
            "dedupe_key": "trial-window|opp-parallel-verify-wait",
            "note": "the same opportunity is enqueued once; a second sighting adds its evidence to the same entry and never adds a second one",
        },
        "expected_windows": {
            "same-need-slack": {
                "start": slack_window[0], "end": slack_window[1], "next_window_start": slack_window[2],
                "expected_wait_minutes_if_missed": minutes_between(slack_window[2], slack_window[1]),
            },
            "same-need-urgent": {
                "start": urgent_window[0], "end": urgent_window[1], "next_window_start": urgent_window[2],
                "expected_wait_minutes_if_missed": minutes_between(urgent_window[2], urgent_window[1]),
            },
        },
        "expected_outcomes": {
            "same-need-urgent-missed": {"result": "missed", "changed_next_schedule": True, "decision_after": "hand_to_owner"},
            "same-need-slack-on-time": {"result": "on_time", "changed_next_schedule": False, "decision_after": "defer_full_build"},
            "same-need-slack-unknown": {"result": "unknown", "changed_next_schedule": False, "decision_after": "defer_full_build"},
        },
        "expected_timing_decisions": {
            "external:trial-window:opp-parallel-verify-wait:slack": "wait",
            "external:trial-window:opp-parallel-verify-wait:urgent": "now",
            "external:trial-window:opp-parallel-verify-wait:no-demand": "stop",
            "external:trial-window:opp-parallel-verify-wait:builder": "now",
            "external:trial-window:opp-parallel-verify-wait:understanding-gap": "owner_review",
            "external:trial-window:opp-parallel-verify-wait:unknown-cost": "owner_review",
        },
    }


def timing_doc():
    """A `harness evolve queue --timing` input (RSI-013 format, issue #86): the same window facts in
    the field names the timing CLI reads. External ids only; every decision is `advice only`."""
    return {
        "as_of": AS_OF,
        "cases": [
            {
                "id": "external:trial-window:opp-parallel-verify-wait:slack",
                "version": "1",
                "hypothesis": "Defer the full parallel-verify build while the trial window still has room and the upstream private-seat change is verifiable on main.",
                "evidence": [
                    "experiments/sell-04/opportunity.json",
                    "experiments/rsi-006/results/full-gate-metrics.json#/answers/m1_wait_minutes",
                    "experiments/sell-08/samples/requests/same-need-slack.json",
                ],
                "reconsider_if": "The upstream private-seat change leaves main or the window closes before the next review.",
                "authorization": "required",
                "latest_start": "2027-01-08T17:10:00+08:00",
                "costs": {
                    "human_minutes": {
                        "save": 60,
                        "delay": 10,
                        "review": 20,
                        "basis": "Illustrative week: the upstream fix already exists, so deferring saves about an hour of build coordination; reviewing costs 20 minutes.",
                    }
                },
                "wait": {
                    "owner": "Seller (trial window)",
                    "trigger": "The next review on 2026-12-28, or the upstream change leaving main.",
                    "review_at": "2026-12-28T09:00:00+08:00",
                    "fallback": "Run the reversible trial in the window and hand the decision to the owner if the change left main.",
                },
            },
            {
                "id": "external:trial-window:opp-parallel-verify-wait:urgent",
                "version": "1",
                "hypothesis": "The trial window closes before the next review: re-evaluate now and schedule the reversible small trial; the full build still waits.",
                "evidence": [
                    "experiments/sell-04/opportunity.json",
                    "experiments/sell-08/samples/requests/same-need-urgent.json",
                ],
                "reconsider_if": "The trial team moves the window past the next review, or the reversible alternative is no longer available.",
                "authorization": "required",
                "latest_start": "2026-12-25T17:10:00+08:00",
                "costs": {
                    "human_minutes": {
                        "save": 15,
                        "delay": 240,
                        "review": 20,
                        "basis": "Illustrative: the small trial costs 15 minutes; letting the window close slips the team to the next window, about 4 hours of waiting.",
                    }
                },
            },
            {
                "id": "external:trial-window:opp-parallel-verify-wait:no-demand",
                "version": "1",
                "hypothesis": "With no demand evidence there is nothing to schedule: stop expanding.",
                "evidence": [
                    "experiments/sell-07/results/decision.json#/arms/1/outcome",
                    "experiments/sell-08/samples/requests/counter-no-demand.json",
                ],
                "reconsider_if": "A qualified delivery appears for the same audience and channel.",
                "authorization": "required",
                "signal": "no_demand",
            },
            {
                "id": "external:trial-window:opp-parallel-verify-wait:builder",
                "version": "1",
                "hypothesis": "Real delivery is blocked by a reproducible failure of the trial action: hand the engineering problem to Builder.",
                "evidence": [
                    "experiments/sell-08/samples/requests/counter-builder.json",
                ],
                "reconsider_if": "The recorded command stops reproducing the blocked delivery.",
                "authorization": "required",
                "signal": "delivery_harm",
            },
            {
                "id": "external:trial-window:opp-parallel-verify-wait:understanding-gap",
                "version": "1",
                "hypothesis": "The reader did not understand the explanation: change the message before scheduling any build.",
                "evidence": [
                    "experiments/sell-08/samples/requests/counter-message.json",
                ],
                "reconsider_if": "The restatement test passes on a rewritten message.",
                "authorization": "required",
            },
            {
                "id": "external:trial-window:opp-parallel-verify-wait:unknown-cost",
                "version": "1",
                "hypothesis": "The waiting loss has never been measured for this team: ask the owner to supply the estimate instead of assuming zero.",
                "evidence": [
                    "experiments/sell-08/samples/requests/same-need-slack.json",
                ],
                "reconsider_if": "The team supplies a measured waiting-loss estimate for the window.",
                "authorization": "required",
                "latest_start": "2027-01-08T17:10:00+08:00",
                "costs": {
                    "human_minutes": {
                        "save": {"unknown": "no measured hours saved for this team's trial window yet"},
                        "delay": 10,
                        "review": 20,
                        "basis": "Illustrative review cost; the saving is unknown and is never written as zero.",
                    }
                },
            },
        ],
    }


def write_json(path, doc):
    directory = os.path.dirname(path)
    if directory:
        os.makedirs(directory, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description="generate the SELL-08 synthetic trial-window samples")
    parser.add_argument("--out", default=HERE, help="directory to write the sample under")
    args = parser.parse_args()
    out = args.out
    for doc in samples():
        write_json(os.path.join(out, "requests", doc["sample_id"] + ".json"), doc)
    for doc in outcomes():
        write_json(os.path.join(out, "outcomes", doc["sample_id"] + ".json"), doc)
    write_json(os.path.join(out, "schedule.json"), schedule_doc())
    write_json(os.path.join(out, "timing.json"), timing_doc())
    print("wrote SELL-08 synthetic samples under %s" % out)


if __name__ == "__main__":
    main()
