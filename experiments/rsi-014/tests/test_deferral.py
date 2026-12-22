#!/usr/bin/env python3
"""RSI-014 (#88) tests: the deferral schema, latest-start back-scheduling, review schedule,
expiry handoff, fixed-clock replays, idempotency, read-only queue reads and rejection stability.

Run: python3 experiments/rsi-014/tests/test_deferral.py
Prints `ok - <name>` lines and a final `rsi014 tests: N/N passed` summary.
Standard library Python only; no wall clock, no network, no model calls, never the real home.
"""

from __future__ import annotations

import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(ROOT))
sys.path.insert(0, ROOT)

import clock  # noqa: E402
import engine  # noqa: E402

SAMPLES = os.path.join(ROOT, "samples")


def base_record(**over):
    record = {
        "schema": "harness.rsi014.deferral/v1",
        "id": "D-rsi014-01",
        "org": "harness",
        "candidate_id": "Q-rsi014-compression",
        "hypothesis_version": "v2",
        "owner": "rsi-owner",
        "started_at": "2026-12-22T00:00:00Z",
        "waiting_for": "upstream brief layout change that might make the work cheaper",
        "trigger": "the upstream release notes show a relevant brief layout capability change",
        "next_review_at": "2026-12-23T00:00:00Z",
        "wait_cap_at": "2026-12-23T00:00:00Z",
        "cadence_days": 7,
        "review_budget": {
            "max_reviews": 3,
            "max_cost_micro": 100000,
            "per_review_micro": 500,
            "wait_per_hour_micro": 1000,
        },
        "fallback": "start implementation now with the current layout and book reverify and rollback",
        "fallback_executor": "tech-lead",
        "commitment": {
            "delivery_at": "2026-12-24T00:00:00Z",
            "implementation_hours": 16,
            "reverify_hours": 4,
            "rollback_hours": 4,
        },
    }
    record.update(over)
    return record


def world(*records, events=None, as_of="2026-12-24T00:00:00Z"):
    return {
        "schema": "harness.rsi014.world/v1",
        "as_of": as_of,
        "org": "harness",
        "deferrals": list(records) or [base_record()],
        "events": list(events or []),
    }


def load_sample(name):
    with open(os.path.join(SAMPLES, name), "r", encoding="utf-8") as handle:
        return json.load(handle)


def run_world(w, state=None):
    return engine.replay(w, state)


def outcomes(decisions):
    return [row["outcome"] for row in decisions]


class SchemaAndRecordTest(unittest.TestCase):
    def test_record_binds_org_candidate_and_hypothesis_version(self):
        record = base_record()
        self.assertEqual(clock.validate(record), [])
        for field, expected in (
            ("org", "harness"),
            ("candidate_id", "Q-rsi014-compression"),
            ("hypothesis_version", "v2"),
        ):
            self.assertEqual(record[field], expected)
        for field in (
            "owner",
            "started_at",
            "waiting_for",
            "trigger",
            "next_review_at",
            "wait_cap_at",
            "review_budget",
            "fallback",
            "fallback_executor",
        ):
            self.assertIn(field, record)

    def test_missing_required_items_are_named_never_shelved_silently(self):
        record = base_record(
            owner="",
            trigger="  ",
            fallback="",
            fallback_executor="",
            wait_cap_at="2026-12-22T00:00:00Z",
            cadence_days=14,
            review_budget={"max_reviews": 0, "max_cost_micro": -1, "per_review_micro": 1, "wait_per_hour_micro": 1},
        )
        gaps = clock.validate(record)
        joined = "\n".join(gaps)
        for needle in (
            "owner:",
            "trigger:",
            "fallback:",
            "fallback_executor:",
            "cadence_days:",
            "review_budget.max_reviews:",
            "review_budget.max_cost_micro:",
            "wait_cap_at:",
        ):
            self.assertIn(needle, joined, joined)
        # A refused record produces no task and every event on it says why.
        state, decisions = run_world(
            world(record, events=[{"at": "2026-12-22T01:00:00Z", "event_id": "e1", "kind": "tick"}])
        )
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertTrue(entry.get("refused"))
        self.assertEqual(entry["gaps"], gaps)
        self.assertEqual(state["tasks"], [])
        self.assertEqual(decisions[0]["outcome"], "refused")
        self.assertEqual(decisions[0]["gaps"], gaps)

    def test_times_must_carry_a_timezone_offset_and_clock_is_explicit(self):
        record = base_record(started_at="2026-12-22T00:00:00")
        gaps = clock.validate(record)
        self.assertTrue(any("started_at" in g and "timezone" in g for g in gaps), gaps)
        with self.assertRaises(ValueError):
            clock.parse_instant("2026-12-22T00:00:00")
        # An offset is accepted and normalised to UTC.
        self.assertEqual(clock.format_instant(clock.parse_instant("2026-12-22T04:00:00+04:00")), "2026-12-22T00:00:00Z")
        # Fixed clock: status_at at the same instant is identical regardless of when it is called.
        ok = base_record()
        first = clock.status_at(ok, "2026-12-22T12:00:00Z")
        second = clock.status_at(ok, "2026-12-22T12:00:00Z")
        self.assertEqual(first, second)
        self.assertEqual(first["state"], "strategic_wait")
        self.assertFalse(first["expired"])


class LatestStartTest(unittest.TestCase):
    def test_latest_start_is_delivery_minus_implementation_reverify_and_rollback(self):
        record = base_record()
        sched = clock.schedule(record)
        # 2026-12-24T00:00Z - (16 + 4 + 4)h = 2026-12-23T00:00Z, 24h after start.
        self.assertEqual(sched["delivery_latest_start_at"], "2026-12-23T00:00:00Z")
        self.assertEqual(sched["latest_start_at"], "2026-12-23T00:00:00Z")
        self.assertEqual(sched["wait_limit_at"], "2026-12-23T00:00:00Z")

    def test_unknown_effort_with_a_hard_deadline_requires_estimate_or_probe(self):
        record = base_record()
        record["commitment"]["implementation_hours"] = {"unknown": "size not estimated"}
        gaps = clock.validate(record)
        self.assertTrue(any("effort_estimate" in g for g in gaps), gaps)
        # An owner estimate due date satisfies it.
        with_estimate = copy.deepcopy(record)
        with_estimate["effort_estimate"] = {"owner_estimate_due_at": "2026-12-22T12:00:00Z"}
        self.assertEqual(clock.validate(with_estimate), [])
        self.assertEqual(clock.schedule(with_estimate)["effort_pending"], "owner_estimate")
        # A bounded probe also satisfies it.
        with_probe = copy.deepcopy(record)
        with_probe["effort_estimate"] = {
            "probe": {"question": "how long is one pass?", "max_hours": 2, "max_cost_micro": 5000, "stop_if": "one pass or 2h"}
        }
        self.assertEqual(clock.validate(with_probe), [])
        sched = clock.schedule(with_probe)
        self.assertEqual(sched["effort_pending"], "probe")
        self.assertEqual(sched["probe_max_hours"], 2)
        self.assertEqual(sched["probe_max_cost_micro"], 5000)
        # A probe without limits is refused.
        bad = copy.deepcopy(record)
        bad["effort_estimate"] = {"probe": {"question": "how long?", "max_hours": 0, "max_cost_micro": -1, "stop_if": ""}}
        self.assertTrue(any("effort_estimate.probe" in g for g in clock.validate(bad)))

    def test_customer_observation_window_is_back_scheduled_the_same_way(self):
        w = load_sample("scenario-window-and-unknown-effort.json")
        record = next(r for r in w["deferrals"] if r["id"] == "D-rsi014-window")
        sched = clock.schedule(record)
        # Delivery 12-26 00:00 - 12h = 12-25 12:00; window start 12-25 00:00 - 12h = 12-24 12:00 (earlier).
        self.assertEqual(sched["delivery_latest_start_at"], "2026-12-25T12:00:00Z")
        self.assertEqual(sched["window_latest_start_at"], "2026-12-24T12:00:00Z")
        self.assertEqual(sched["latest_start_at"], "2026-12-24T12:00:00Z")

    def test_without_a_hard_deadline_there_is_still_a_wait_cap(self):
        w = load_sample("scenario-window-and-unknown-effort.json")
        record = next(r for r in w["deferrals"] if r["id"] == "D-rsi014-open")
        self.assertNotIn("commitment", record)
        sched = clock.schedule(record)
        self.assertIsNone(sched["latest_start_at"])
        self.assertEqual(sched["wait_cap_at"], "2027-01-21T00:00:00Z")
        self.assertEqual(sched["wait_limit_at"], "2027-01-21T00:00:00Z")
        # Removing the wait cap is refused: an open wait always has an upper bound.
        no_cap = base_record()
        del no_cap["wait_cap_at"]
        self.assertTrue(any("wait_cap_at" in g for g in clock.validate(no_cap)))
        # Reaching the cap still expires the item, even with no deadline.
        state, decisions = run_world(
            world(record, events=[{"at": "2027-01-21T00:00:00Z", "event_id": "cap", "kind": "tick"}])
        )
        self.assertEqual(state["deferrals"]["D-rsi014-open"]["record"]["state"], "expired_overdue")
        self.assertIn("wait_cap_reached", decisions[0]["expired_reasons"])


class ReviewScheduleTest(unittest.TestCase):
    def test_planned_review_is_the_earliest_of_cadence_latest_start_and_cap(self):
        record = base_record()
        sched = clock.schedule(record)
        # cadence 12-29, latest start 12-23, cap 12-23 -> 12-23.
        self.assertEqual(sched["cadence_first_review_at"], "2026-12-29T00:00:00Z")
        self.assertEqual(sched["review_bound_at"], "2026-12-23T00:00:00Z")
        self.assertEqual(sched["planned_review_at"], "2026-12-23T00:00:00Z")
        # When the cap and latest start are far, cadence decides.
        long_wait = base_record(
            wait_cap_at="2027-02-01T00:00:00Z", next_review_at="2026-12-29T00:00:00Z"
        )
        long_wait["commitment"]["delivery_at"] = "2027-02-01T00:00:00Z"
        self.assertEqual(clock.validate(long_wait), [])
        self.assertEqual(clock.schedule(long_wait)["planned_review_at"], "2026-12-29T00:00:00Z")

    def test_first_review_is_at_most_seven_days_and_an_enterprise_may_shorten_it(self):
        self.assertEqual(clock.validate(base_record(cadence_days=7)), [])
        self.assertEqual(clock.validate(base_record(cadence_days=2)), [])
        self.assertTrue(any("cadence_days" in g for g in clock.validate(base_record(cadence_days=14))))
        short = base_record(cadence_days=2, next_review_at="2026-12-24T00:00:00Z", wait_cap_at="2026-12-28T00:00:00Z")
        short["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        self.assertEqual(clock.validate(short), [])
        self.assertEqual(clock.schedule(short)["cadence_first_review_at"], "2026-12-24T00:00:00Z")
        # A next review later than the planned bound is refused (silent overrun is a gap).
        late = base_record(next_review_at="2026-12-30T00:00:00Z")
        self.assertTrue(any("next_review_at" in g for g in clock.validate(late)))

    def test_relevant_change_worsened_blockage_and_earlier_window_trigger_immediate_review(self):
        for signal_kind, extra in (
            ("relevant_change", {}),
            ("blockage_worsened", {}),
            ("window_moved_earlier", {"window_start_at": "2026-12-24T12:00:00Z"}),
        ):
            w = world(
                base_record(wait_cap_at="2026-12-27T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
                events=[
                    {
                        "at": "2026-12-22T06:00:00Z",
                        "event_id": "ev-signal",
                        "kind": "signal",
                        "deferral_id": "D-rsi014-01",
                        "signal_kind": signal_kind,
                        **extra,
                    }
                ],
            )
            state, decisions = run_world(w)
            entry = state["deferrals"]["D-rsi014-01"]
            self.assertEqual(decisions[0]["outcome"], "recheck_due_immediately", (signal_kind, decisions[0]))
            self.assertEqual(entry["record"]["state"], "recheck_due")
            self.assertEqual(entry["record"]["next_review_at"], "2026-12-22T06:00:00Z")
            if signal_kind == "window_moved_earlier":
                # Window start 12-24 12:00 - 24h = 12-23 12:00, earlier than delivery's 12-23 00:00? No:
                # delivery 12-24 00:00 - 24h = 12-23 00:00 is earlier, so latest start stays 12-23 00:00.
                self.assertEqual(decisions[0]["window"]["new_window_latest_start_at"], "2026-12-23T12:00:00Z")
                self.assertEqual(decisions[0]["window"]["new_latest_start_at"], "2026-12-23T00:00:00Z")

    def test_review_compares_changes_and_does_not_rerun_the_experiment_when_trigger_is_not_met(self):
        w = world(
            base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
            events=[
                {
                    "at": "2026-12-22T06:00:00Z",
                    "event_id": "rev-1",
                    "kind": "review",
                    "deferral_id": "D-rsi014-01",
                    "trigger_met": False,
                    "observed": "release notes only; measured behaviour identical",
                    "changes": ["brief text: identical"],
                    "rerun_experiment": True,
                }
            ],
        )
        w["deferrals"][0]["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertEqual(decisions[0]["outcome"], "recheck_no_change")
        self.assertFalse(decisions[0]["rerun_experiment"], "a review without a trigger never reruns the experiment")
        self.assertEqual(entry["record"]["reviews_used"], 1)
        self.assertEqual(len(entry["reviews"]), 1)
        self.assertFalse(entry["reviews"][0]["rerun_experiment"])
        self.assertTrue(entry["reviews"][0]["rerun_requested"], "the request is recorded but not honoured")
        # Next review is min(now + cadence, latest start, wait cap): cadence 12-29 06:00,
        # latest start 12-30-24h = 12-29 00:00, cap 12-28 00:00 -> the cap.
        self.assertEqual(entry["record"]["next_review_at"], "2026-12-28T00:00:00Z")

    def test_review_with_trigger_met_records_the_change(self):
        w = world(
            base_record(wait_cap_at="2026-12-27T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
            events=[
                {
                    "at": "2026-12-22T06:00:00Z",
                    "event_id": "rev-met",
                    "kind": "review",
                    "deferral_id": "D-rsi014-01",
                    "trigger_met": True,
                    "observed": "measured brief input share doubled",
                    "changes": ["measured input share: 2x"],
                },
                {"at": "2026-12-24T00:00:00Z", "event_id": "tick-after", "kind": "tick", "deferral_id": "D-rsi014-01"},
            ],
        )
        w["deferrals"][0]["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        state, decisions = run_world(w)
        self.assertEqual(decisions[0]["outcome"], "trigger_met")
        self.assertEqual(state["deferrals"]["D-rsi014-01"]["record"]["state"], "trigger_met")
        self.assertEqual(decisions[1]["outcome"], "noop_trigger_met")


class ClockBoundaryTest(unittest.TestCase):
    def test_scheduled_review_becomes_due_when_time_reaches_the_planned_bound(self):
        record = base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z")
        record["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        self.assertEqual(clock.schedule(record)["planned_review_at"], "2026-12-23T00:00:00Z")
        before = clock.status_at(record, "2026-12-22T23:59:59Z")
        due = clock.status_at(record, "2026-12-23T00:00:00Z")
        self.assertEqual(before["state"], "strategic_wait")
        self.assertEqual(due["state"], "recheck_due")
        self.assertFalse(due["expired"])

    def test_signal_during_pause_ends_the_pause_bucket_and_schedules_review(self):
        w = world(
            base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
            events=[
                {"at": "2026-12-22T02:00:00Z", "event_id": "p1", "kind": "pause", "deferral_id": "D-rsi014-01"},
                {
                    "at": "2026-12-22T05:00:00Z",
                    "event_id": "s1",
                    "kind": "signal",
                    "deferral_id": "D-rsi014-01",
                    "signal_kind": "blockage_worsened",
                },
            ],
        )
        w["deferrals"][0]["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertEqual(decisions[0]["outcome"], "manual_pause")
        self.assertEqual(decisions[1]["outcome"], "recheck_due_immediately")
        self.assertEqual(entry["record"]["state"], "recheck_due")
        # 3 paused hours (02:00-05:00) were excluded from wait cost; 2 active hours remain (00:00-02:00).
        self.assertEqual(entry["record"]["excluded_seconds"], 10800.0)
        self.assertEqual(entry["record"]["state_seconds"].get("manual_pause"), 10800.0)
        self.assertEqual(clock.spend_micro(entry["record"], "2026-12-22T05:00:00Z"), 2000)


class ExpiryAndDecisionTest(unittest.TestCase):
    def test_reaching_latest_start_cap_or_review_allowance_hands_off_without_auto_extension(self):
        # 1. latest start / wait cap reached at 24h: a tick hands off once.
        state, decisions = run_world(
            world(events=[{"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"}])
        )
        self.assertEqual(decisions[0]["outcome"], "expired_overdue")
        self.assertIn("latest_start_reached", decisions[0]["expired_reasons"])
        self.assertIn("wait_cap_reached", decisions[0]["expired_reasons"])
        self.assertEqual(state["deferrals"]["D-rsi014-01"]["record"]["state"], "expired_overdue")
        self.assertEqual(len(state["tasks"]), 1)
        self.assertEqual(state["tasks"][0]["executor"], "tech-lead")

        # 2. review allowance exhausted: max_reviews 2; the first review is normal, the second
        #    uses the last allowance and with no trigger met hands the item off.
        w = world(
            base_record(max_reviews=2, wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
            events=[
                {"at": "2026-12-22T06:00:00Z", "event_id": "r1", "kind": "review", "deferral_id": "D-rsi014-01", "trigger_met": False},
                {"at": "2026-12-22T07:00:00Z", "event_id": "r2", "kind": "review", "deferral_id": "D-rsi014-01", "trigger_met": False},
            ],
        )
        w["deferrals"][0]["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        w["deferrals"][0]["review_budget"]["max_reviews"] = 2
        w["deferrals"][0]["wait_cap_at"] = "2026-12-28T00:00:00Z"
        state, decisions = run_world(w)
        self.assertEqual(decisions[0]["outcome"], "recheck_no_change")
        self.assertEqual(decisions[1]["outcome"], "expired_overdue")
        self.assertIn("review_allowance_exhausted", decisions[1]["expired_reasons"])
        self.assertEqual(state["deferrals"]["D-rsi014-01"]["record"]["state"], "expired_overdue")
        self.assertEqual(len(state["tasks"]), 1)

        # 3. no auto-extension: a signal or tick after expiry does not reopen the item.
        w2 = world(
            events=[
                {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                {
                    "at": "2026-12-23T05:00:00Z",
                    "event_id": "sig-late",
                    "kind": "signal",
                    "deferral_id": "D-rsi014-01",
                    "signal_kind": "relevant_change",
                },
                {"at": "2026-12-23T06:00:00Z", "event_id": "t2", "kind": "tick", "deferral_id": "D-rsi014-01"},
            ]
        )
        state, decisions = run_world(w2)
        self.assertEqual(decisions[1]["outcome"], "expired_overdue")
        self.assertTrue(decisions[1].get("ignored_while_expired"))
        self.assertEqual(state["deferrals"]["D-rsi014-01"]["record"]["state"], "expired_overdue")
        self.assertEqual(len(state["tasks"]), 1, "only one handoff task is created")

    def test_expiry_handoff_requires_a_person_to_execute_fallback_stop_or_replan(self):
        # A tick only hands the item to the executor: the state stays expired_overdue and no
        # fallback runs until a person decides.
        state, decisions = run_world(
            world(
                events=[
                    {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                ]
            )
        )
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertEqual(entry["record"]["state"], "expired_overdue")
        self.assertEqual(entry["record"]["handoff_task"], "fallback:D-rsi014-01")
        self.assertEqual(state["tasks"][0]["executor"], "tech-lead")
        self.assertEqual(entry["decisions"], [], "no fallback ran without a person")

    def test_decide_rejects_anonymous_decision_maker(self):
        w = world(
            events=[
                {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                {"at": "2026-12-23T00:10:00Z", "event_id": "d1", "kind": "decide", "deferral_id": "D-rsi014-01", "decision": "execute_fallback"},
            ]
        )
        with self.assertRaises(ValueError):
            run_world(w)

    def test_fallback_stop_and_replan_keep_original_start_cost_reason_and_decision_maker(self):
        for decision, terminal in (("execute_fallback", "expired_fallback"), ("stop", "expired_stop")):
            w = world(
                events=[
                    {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                    {
                        "at": "2026-12-23T00:10:00Z",
                        "event_id": "d1",
                        "kind": "decide",
                        "deferral_id": "D-rsi014-01",
                        "decision": decision,
                        "decided_by": "tech-lead",
                        "reason": "wait budget used",
                    },
                ]
            )
            state, decisions = run_world(w)
            entry = state["deferrals"]["D-rsi014-01"]
            self.assertEqual(entry["record"]["state"], terminal)
            self.assertEqual(decisions[1]["decided_by"], "tech-lead")
            self.assertEqual(decisions[1]["original_started_at"], "2026-12-22T00:00:00Z")
            self.assertGreater(decisions[1]["cumulative_wait_cost_micro"], 0)

        # Replan: records reason, decision maker, new cap, keeps original start and cumulative cost.
        w = world(
            events=[
                {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                {
                    "at": "2026-12-23T00:10:00Z",
                    "event_id": "d1",
                    "kind": "decide",
                    "deferral_id": "D-rsi014-01",
                    "decision": "replan",
                    "decided_by": "owner",
                    "reason": "vendor promises a release on Dec 26",
                    "new_delivery_at": "2026-12-27T00:00:00Z",
                    "new_wait_cap_at": "2026-12-26T00:00:00Z",
                    "new_next_review_at": "2026-12-24T00:00:00Z",
                },
            ]
        )
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertEqual(decisions[1]["outcome"], "replanned")
        self.assertEqual(entry["record"]["state"], "strategic_wait")
        self.assertEqual(len(entry["extensions"]), 1)
        ext = entry["extensions"][0]
        self.assertEqual(ext["decided_by"], "owner")
        self.assertEqual(ext["reason"], "vendor promises a release on Dec 26")
        self.assertEqual(ext["original_started_at"], "2026-12-22T00:00:00Z")
        self.assertEqual(ext["previous_wait_cap_at"], "2026-12-23T00:00:00Z")
        self.assertEqual(ext["new_wait_cap_at"], "2026-12-26T00:00:00Z")
        self.assertGreater(ext["cumulative_wait_cost_micro"], 0)
        self.assertEqual(entry["original_started_at"], "2026-12-22T00:00:00Z")
        # A replan with no reason is refused.
        bad = world(
            events=[
                {"at": "2026-12-23T00:00:00Z", "event_id": "t1", "kind": "tick", "deferral_id": "D-rsi014-01"},
                {"at": "2026-12-23T00:10:00Z", "event_id": "d1", "kind": "decide", "deferral_id": "D-rsi014-01", "decision": "replan", "decided_by": "owner"},
            ]
        )
        with self.assertRaises(ValueError):
            run_world(bad)

    def test_manual_pause_awaiting_authorization_and_strategic_wait_are_separate(self):
        w = world(
            base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
            events=[
                {"at": "2026-12-22T02:00:00Z", "event_id": "p1", "kind": "pause", "deferral_id": "D-rsi014-01", "decided_by": "owner"},
                {"at": "2026-12-22T04:00:00Z", "event_id": "a1", "kind": "authorization_needed", "deferral_id": "D-rsi014-01", "who": "security"},
                {"at": "2026-12-22T06:00:00Z", "event_id": "r1", "kind": "resume", "deferral_id": "D-rsi014-01", "decided_by": "owner"},
                {"at": "2026-12-22T07:00:00Z", "event_id": "g1", "kind": "authorization_granted", "deferral_id": "D-rsi014-01", "decided_by": "security"},
            ],
        )
        w["deferrals"][0]["commitment"]["delivery_at"] = "2026-12-30T00:00:00Z"
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        self.assertEqual(outcomes(decisions), ["manual_pause", "awaiting_authorization", "resumed", "authorization_granted"])
        self.assertEqual(entry["record"]["state"], "strategic_wait")
        # The two paused hours (02:00 -> 06:00) are not charged as wait cost.
        at = "2026-12-22T06:00:00Z"
        spent = clock.spend_micro(entry["record"], at)
        # Active time: 6h total - 2h paused = 4h at 1000 micro/hour = 4000 micro.
        self.assertEqual(spent, 4000)

        # Intermediate states are visible and distinct at their instant.
        paused_state, _ = run_world(
            world(
                base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
                events=[{"at": "2026-12-22T02:00:00Z", "event_id": "p1", "kind": "pause", "deferral_id": "D-rsi014-01"}],
            )
        )
        self.assertEqual(clock.status_at(paused_state["deferrals"]["D-rsi014-01"]["record"], "2026-12-22T03:00:00Z")["state"], "manual_pause")
        auth_state, _ = run_world(
            world(
                base_record(wait_cap_at="2026-12-28T00:00:00Z", next_review_at="2026-12-23T00:00:00Z"),
                events=[{"at": "2026-12-22T02:00:00Z", "event_id": "a1", "kind": "authorization_needed", "deferral_id": "D-rsi014-01"}],
            )
        )
        self.assertEqual(clock.status_at(auth_state["deferrals"]["D-rsi014-01"]["record"], "2026-12-22T03:00:00Z")["state"], "awaiting_authorization")
        calm = base_record(wait_cap_at="2026-12-29T00:00:00Z", next_review_at="2026-12-27T00:00:00Z")
        self.assertEqual(clock.status_at(calm, "2026-12-22T03:00:00Z")["state"], "strategic_wait")


class FixedClockReplayTest(unittest.TestCase):
    def test_delivery_48h_scenario(self):
        w = load_sample("scenario-delivery-48h.json")
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        sched = entry["record"]
        # Latest start: 48h - 16h - 4h - 4h = 24h after start.
        first = clock.status_at(entry["record"], "2026-12-22T00:00:00Z")
        self.assertEqual(first["schedule"]["latest_start_at"], "2026-12-23T00:00:00Z")
        # Hour 6: a relevant change triggers an immediate review; no change -> no rerun.
        self.assertEqual(decisions[0]["outcome"], "recheck_due_immediately")
        self.assertEqual(decisions[0]["signal_kind"], "relevant_change")
        self.assertEqual(decisions[1]["outcome"], "recheck_no_change")
        self.assertFalse(decisions[1]["rerun_experiment"])
        # Duplicate signal (same event id) is a no-op.
        self.assertEqual(decisions[2]["outcome"], "duplicate")
        self.assertTrue(decisions[2]["duplicate"])
        # Hour 24: no change -> expiry hands off to the fallback executor.
        self.assertEqual(decisions[3]["outcome"], "expired_overdue")
        self.assertIn("latest_start_reached", decisions[3]["expired_reasons"])
        self.assertEqual(decisions[4]["outcome"], "duplicate")
        # The person executes the fallback at hour 24:10.
        self.assertEqual(decisions[5]["outcome"], "expired_fallback")
        self.assertEqual(entry["record"]["state"], "expired_fallback")
        self.assertEqual(len(state["tasks"]), 1)

    def test_restart_at_30h_recognises_overdue_and_never_creates_a_second_task(self):
        w = load_sample("scenario-restart-at-30h.json")
        state, decisions = run_world(w)
        entry = state["deferrals"]["D-rsi014-01"]
        # At 30h the latest start (24h) has passed: overdue by 6h = 21600 s.
        restart = decisions[2]
        self.assertEqual(restart["outcome"], "restart_expired_overdue")
        self.assertEqual(restart["overdue_by_seconds"], 21600)
        self.assertTrue(restart["expired"])
        self.assertIn("latest_start_reached", restart["expired_reasons"])
        self.assertEqual(entry["record"]["state"], "expired_overdue")
        # Repeat restart (same event id) is idempotent.
        self.assertEqual(decisions[3]["outcome"], "duplicate")
        self.assertEqual(len(state["tasks"]), 1, "no second task from duplicate signals or restarts")
        # Running the same replay a second time on top of the persisted state adds nothing.
        state2, decisions2 = engine.replay(w, state=copy.deepcopy(state))
        self.assertEqual(len(state2["tasks"]), 1)
        self.assertEqual([d["outcome"] for d in decisions2], ["duplicate"] * len(decisions2))

    def test_duplicate_signal_is_idempotent_across_a_persisted_state_reload(self):
        w = load_sample("scenario-delivery-48h.json")
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "state.json")
            state, first = engine.replay(w, out_state_path=path)
            reloaded = engine.load_json(path)
            state2, second = engine.replay(w, state=reloaded)
            self.assertEqual(len(state2["tasks"]), 1)
            self.assertEqual(len(first), len(second))
            self.assertTrue(all(row["outcome"] == "duplicate" for row in second), second)


class LocalSamplesTest(unittest.TestCase):
    def test_all_samples_are_valid_worlds_and_replay_cleanly(self):
        names = sorted(n for n in os.listdir(SAMPLES) if n.endswith(".json"))
        self.assertGreaterEqual(len(names), 4)
        for name in names:
            w = load_sample(name)
            self.assertEqual(w["schema"], "harness.rsi014.world/v1", name)
            state, decisions = engine.replay(w)
            self.assertEqual(state["schema"], "harness.rsi014.state/v1", name)
            self.assertEqual(len(decisions), len(w.get("events", [])), name)

    def test_transitions_table_is_machine_readable_and_complete(self):
        with open(os.path.join(ROOT, "transitions.json"), "r", encoding="utf-8") as handle:
            table = json.load(handle)
        self.assertEqual(table["schema"], "harness.rsi014.transitions/v1")
        self.assertGreaterEqual(len(table["transitions"]), 15)
        for row in table["transitions"]:
            for key in ("from", "event", "guard", "to", "action"):
                self.assertIn(key, row)
        targets = {row["to"] for row in table["transitions"]}
        for state in ("strategic_wait", "manual_pause", "awaiting_authorization", "recheck_due", "expired_overdue", "expired_fallback", "expired_stop"):
            self.assertIn(state, table["states"])
        for row in table["transitions"]:
            self.assertTrue(row["to"] in targets or row["to"] in ("unchanged", "refused"), row)
        events = {row["event"] for row in table["transitions"]}
        for event in ("relevant_change", "blockage_worsened", "window_moved_earlier", "duplicate_signal", "restart"):
            self.assertIn(event, events)

    def test_schema_file_is_versioned_json_schema(self):
        with open(os.path.join(ROOT, "schema.json"), "r", encoding="utf-8") as handle:
            schema = json.load(handle)
        self.assertEqual(schema["$id"], "harness.rsi014.deferral/v1")
        self.assertIn("required", schema)
        for field in ("org", "candidate_id", "hypothesis_version", "owner", "started_at", "trigger", "next_review_at", "wait_cap_at", "review_budget", "fallback", "fallback_executor"):
            self.assertIn(field, schema["required"])
        self.assertEqual(schema["properties"]["schema"]["const"], "harness.rsi014.deferral/v1")


class RealBinaryQueueTest(unittest.TestCase):
    """Reads the queue with the real harness binary in a scratch home: read-only, and a rejected
    hypothesis does not come back because time passed."""

    def setUp(self):
        self.binary = os.environ.get("HARNESS_BIN") or os.path.join(REPO, "target", "debug", "harness")
        if not os.path.exists(self.binary):
            self.skipTest("harness binary not built; set HARNESS_BIN or build target/debug/harness")
        self.scratch = tempfile.mkdtemp(prefix="rsi014-queue-")
        home = os.path.join(self.scratch, "home")
        self.home = home
        self.fakehome = os.path.join(self.scratch, "fakehome")
        os.makedirs(os.path.join(home, "engineers", "default", "tasks", "T-harness-20261222-rsi014"), exist_ok=True)
        os.makedirs(os.path.join(home, "engineers", "default", "journal"), exist_ok=True)
        os.makedirs(self.fakehome, exist_ok=True)
        with open(os.path.join(home, "engineers", "default", "engineer.toml"), "w", encoding="utf-8") as handle:
            handle.write('[engineer]\nid = "rsi-014-sample"\n')
        with open(os.path.join(home, "machine.toml"), "w", encoding="utf-8") as handle:
            handle.write('default = "default"\n')
        task = {
            "id": "T-harness-20261222-rsi014",
            "title": "rsi-014 sample task",
            "goal": "show the research queue",
            "state": "active",
            "created": "2026-12-22T09:00:00Z",
            "started": "2026-12-22T09:00:00Z",
            "updated": "2026-12-22T09:00:00Z",
            "root": REPO,
            "base": "",
            "dod": [],
            "history": [],
        }
        with open(os.path.join(home, "engineers", "default", "tasks", "T-harness-20261222-rsi014", "task.json"), "w", encoding="utf-8") as handle:
            json.dump(task, handle, indent=2)
        journal = [
            {"ts": "2026-12-22T09:05:00Z", "kind": "stop.block", "engineer": "rsi-014-sample", "project": "harness", "session": "s1", "task": "T-harness-20261222-rsi014", "open": ["D1"]},
            {"ts": "2026-12-22T09:06:00Z", "kind": "stop.block", "engineer": "rsi-014-sample", "project": "harness", "session": "s2", "task": "T-harness-20261222-rsi014", "open": ["D1"]},
        ]
        with open(os.path.join(home, "engineers", "default", "journal", "2026-12.jsonl"), "w", encoding="utf-8") as handle:
            for row in journal:
                handle.write(json.dumps(row) + "\n")

    def tearDown(self):
        shutil.rmtree(self.scratch, ignore_errors=True)

    def run_harness(self, args, now):
        env = dict(os.environ)
        env.update(
            {
                "HARNESS_HOME": self.home,
                "HOME": self.fakehome,
                "HARNESS_NOW": now,
            }
        )
        proc = subprocess.run([self.binary] + args, capture_output=True, text=True, env=env)
        return proc.returncode, proc.stdout, proc.stderr

    def tree_snapshot(self):
        rows = []
        for base, _dirs, files in os.walk(self.scratch):
            for name in files:
                path = os.path.join(base, name)
                rows.append((os.path.relpath(path, self.scratch), os.path.getsize(path)))
        return sorted(rows)

    def test_reading_the_queue_is_read_only_and_does_not_dispatch(self):
        before = self.tree_snapshot()
        code, out, err = self.run_harness(["evolve", "queue", "--json"], "2026-12-22T12:00:00Z")
        self.assertEqual(code, 0, err)
        queue = json.loads(out)
        self.assertGreaterEqual(len(queue["ranked"]), 1)
        after = self.tree_snapshot()
        self.assertEqual(before, after, "reading the queue must not write a task, review or reservation")
        # A second read at a later fixed clock gives the same queue.
        code2, out2, err2 = self.run_harness(["evolve", "queue", "--json"], "2027-01-15T12:00:00Z")
        self.assertEqual(code2, 0, err2)
        self.assertEqual(json.loads(out2)["ranked"], queue["ranked"])

    def test_a_rejected_item_does_not_return_because_time_passed(self):
        code, out, err = self.run_harness(["evolve", "queue", "--json"], "2026-12-22T12:00:00Z")
        self.assertEqual(code, 0, err)
        queue = json.loads(out)
        target = queue["ranked"][0]["id"]
        code, out, err = self.run_harness(["evolve", "reject", target, "--reason", "one-off wall, not worth a check"], "2026-12-22T12:01:00Z")
        self.assertEqual(code, 0, err)
        self.assertIn("leaves the queue", out)
        # Same evidence again, days later: stays suppressed, not reopened.
        code, out, err = self.run_harness(["evolve", "queue", "--json"], "2027-03-01T12:00:00Z")
        self.assertEqual(code, 0, err)
        later = json.loads(out)
        self.assertTrue(any(row["id"] == target for row in later["suppressed"]), later["suppressed"])
        self.assertFalse(any(row["id"] == target for row in later["ranked"]), later["ranked"])
        self.assertEqual(later["reopened"], [], "time passing is not evidence")
        # A deferral record pointing at the rejected item reaches its own expiry on time, yet
        # that does not re-arm the rejected hypothesis in the queue.
        record = base_record(candidate_id=target, wait_cap_at="2027-04-01T00:00:00Z", next_review_at="2026-12-29T00:00:00Z")
        record["commitment"]["delivery_at"] = "2027-04-02T00:00:00Z"
        state, decisions = run_world(
            world(
                record,
                events=[
                    {"at": "2027-03-01T12:00:00Z", "event_id": "t", "kind": "tick", "deferral_id": "D-rsi014-01"}
                ],
            )
        )
        # The deferral expires by its own cost cap (100h of waiting at 1000 micro/h exceeds 100000).
        self.assertEqual(decisions[0]["outcome"], "expired_overdue")
        self.assertIn("cost_cap_reached", decisions[0]["expired_reasons"])
        code, out, err = self.run_harness(["evolve", "queue", "--json"], "2027-03-02T12:00:00Z")
        still = json.loads(out)
        self.assertFalse(any(row["id"] == target for row in still["ranked"]))
        self.assertTrue(any(row["id"] == target for row in still["suppressed"]))


if __name__ == "__main__":
    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2)
    result = runner.run(unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__]))
    total = result.testsRun
    passed = total - len(result.failures) - len(result.errors)
    print("rsi014 tests: %d/%d passed" % (passed, total))
    sys.exit(0 if not result.failures and not result.errors else 1)
