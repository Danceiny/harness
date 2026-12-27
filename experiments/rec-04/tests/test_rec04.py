#!/usr/bin/env python3
"""REC-04 (#422) tests: the read-only, replayable decisions of `blocks.py`.

What the tests hold the engine to:
  * the normal chain — a block asks the blocking party once for the material, a nudge before the
    deadline is withheld, the material queues the task again;
  * cross-task: two tasks blocked on the same material share one ask, and one delivery queues
    both; a block that names material which already arrived is queued at once;
  * the deadline: nothing before it, exactly one recheck after it, to the first step of the
    escalation path, and a second nudge sends no second recheck;
  * release: only when every material arrived, and only from the blocking party; material from
    another party, or material nobody asked for, is a fact that unblocks nothing;
  * the escalation path: a block without one holds the task, is named as a defect, and still owes
    a recheck with nobody to escalate to;
  * order and repeats: a backwards number, a backwards timestamp, a repeated number, a reused id,
    a restated fact, a second delivery — each refused or ignored, each leaving the decisions as
    they were; a missing number never releases anything;
  * a task blocked again loses its pending requeue, and the second recheck and requeue of a task
    carry their attempt in the key;
  * keys: the same events give the same keys, and the keys of independent blocks do not depend on
    the order they arrived in;
  * the fold reads no clock, opens no file and starts no process; the CLI writes nothing and never
    calls `harness`;
  * every fixture matches the expectation written in it; the protocol agrees with the code; the
    samples hold nothing private.

Run: python3 experiments/rec-04/tests/test_rec04.py
Prints `ok - <name>` lines and a final `rec04 tests: N/N passed` summary.
Standard library Python only (3.9-compatible); no network, no clock, never the real home.
"""
from __future__ import annotations

import ast
import builtins
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

import blocks  # noqa: E402
import replay  # noqa: E402

REASONS = {
    "malformed", "duplicate-seq", "duplicate-id", "seq-regression", "time-regression",
    "missing-reference", "conflict",
}
STATUSES = {"open", "pending", "satisfied", "revoked"}
FIXTURE_NAMES = [
    "counter-due-recheck", "counter-duplicate", "counter-malformed", "counter-missing-event",
    "counter-no-escalation-path", "counter-no-release-before-material", "counter-nudge-not-due",
    "counter-out-of-order", "counter-reblock", "synthetic-cross-task", "synthetic-one-block",
    "synthetic-partial-material",
]
DAY = "2026-05-04"


# --- building streams ---------------------------------------------------------------------------


def clock(minute):
    return "%sT%02d:%02d:00Z" % (DAY, 9 + minute // 60, minute % 60)


def at(text):
    return "%sT%s:00Z" % (DAY, text)


def ev(seq, moment, ident, kind, **fields):
    event = {"seq": seq, "at": moment, "id": ident, "kind": kind, "origin": "synthetic"}
    event.update(fields)
    return event


def block(seq, minute, ident, task, blocker, needs, due, escalation=("owner",)):
    fields = {"task": task, "blocker": blocker, "needs": list(needs), "due": due}
    if escalation is not None:
        fields["escalation"] = list(escalation)
    return ev(seq, clock(minute), ident, "block", **fields)


def material(seq, minute, ident, blocker, name):
    return ev(seq, clock(minute), ident, "material", blocker=blocker, material=name)


def nudge(seq, minute, ident, task):
    return ev(seq, clock(minute), ident, "nudge", task=task)


def keys(report, kind=None):
    return [a["key"] for a in report["actions"] if kind is None or a["kind"] == kind]


def action(report, key):
    for entry in report["actions"]:
        if entry["key"] == key:
            return entry
    raise AssertionError("no action %s in %s" % (key, [a["key"] for a in report["actions"]]))


def task(report, name):
    for entry in report["tasks"]:
        if entry["task"] == name:
            return entry
    raise AssertionError("no task %s in the report" % name)


def rejected(report):
    return [(r["seq"], r["id"], r["reason"]) for r in report["rejected"]]


def fixture(name):
    return replay.load_fixture(os.path.join(replay.FIXTURES, name + ".json"))


def all_reports():
    return [blocks.decide(f["events"], now=f.get("now")) for f in map(fixture, FIXTURE_NAMES)]


class TheChain(unittest.TestCase):
    def test_a_block_asks_the_blocking_party_once_for_the_material_it_lacks(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
        ])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])
        ask = action(report, "ask:team-dba:db-dump")
        self.assertEqual((ask["kind"], ask["status"], ask["tasks"]), ("ask", "open", ["T-pay"]))
        self.assertEqual(ask["emitted_by"], "b")
        self.assertEqual(report["open"], ["ask:team-dba:db-dump"])
        held = task(report, "T-pay")
        self.assertEqual(held["state"], "blocked")
        self.assertEqual(held["waiting_for"], ["db-dump"])
        self.assertIsNone(held["requeue"])
        self.assertEqual(held["ask"], ["ask:team-dba:db-dump"])

    def test_the_material_queues_the_task_again_and_satisfies_the_ask(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "team-dba", "db-dump"),
        ])
        self.assertEqual(action(report, "ask:team-dba:db-dump")["status"], "satisfied")
        requeue = action(report, "requeue:T-pay")
        self.assertEqual((requeue["kind"], requeue["status"]), ("requeue", "pending"))
        self.assertEqual(report["open"], ["requeue:T-pay"])
        self.assertEqual(task(report, "T-pay")["state"], "queued")
        self.assertEqual(task(report, "T-pay")["waiting_for"], [])

    def test_two_tasks_blocked_on_the_same_material_share_one_ask(self):
        report = blocks.decide([
            block(1, 0, "b1", "T-pay", "T-refund", ["spec"], at("12:00")),
            block(2, 5, "b2", "T-ledger", "T-refund", ["spec"], at("13:00")),
        ])
        self.assertEqual(keys(report, "ask"), ["ask:T-refund:spec"])
        self.assertEqual(action(report, "ask:T-refund:spec")["tasks"], ["T-ledger", "T-pay"])
        self.assertEqual(len(report["tasks"]), 2)

    def test_one_delivery_queues_every_task_that_waited_for_it(self):
        report = blocks.decide([
            block(1, 0, "b1", "T-pay", "T-refund", ["spec"], at("12:00")),
            block(2, 5, "b2", "T-ledger", "T-refund", ["spec"], at("13:00")),
            material(3, 30, "m", "T-refund", "spec"),
        ])
        self.assertEqual(report["open"], ["requeue:T-ledger", "requeue:T-pay"])
        self.assertEqual([t["state"] for t in report["tasks"]], ["queued", "queued"])

    def test_a_task_is_queued_again_only_when_every_material_arrived(self):
        events = [
            block(1, 0, "b", "T-pay", "vendor-kyc", ["kyc-report", "creds"], at("12:00")),
            material(2, 30, "m1", "vendor-kyc", "kyc-report"),
            material(3, 60, "m2", "vendor-kyc", "creds"),
        ]
        after_first = blocks.decide(events[:2])
        self.assertEqual(keys(after_first, "requeue"), [])
        self.assertEqual(task(after_first, "T-pay")["state"], "blocked")
        self.assertEqual(task(after_first, "T-pay")["waiting_for"], ["creds"])
        self.assertEqual(
            action(after_first, "ask:vendor-kyc:kyc-report")["status"], "satisfied"
        )
        self.assertEqual(action(after_first, "ask:vendor-kyc:creds")["status"], "open")
        after_second = blocks.decide(events)
        self.assertEqual(keys(after_second, "requeue"), ["requeue:T-pay"])

    def test_material_that_arrived_before_the_block_queues_the_task_at_once(self):
        report = blocks.decide([
            material(1, 0, "m", "team-dba", "db-dump"),
            block(2, 30, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
        ])
        self.assertEqual(keys(report), ["requeue:T-pay"])
        self.assertEqual(report["materials"][0]["needed_by"], [])
        self.assertEqual(task(report, "T-pay")["state"], "queued")


class TheDeadline(unittest.TestCase):
    def test_nothing_is_sent_before_the_deadline_and_every_nudge_is_withheld(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            nudge(2, 10, "n1", "T-pay"),
            nudge(3, 20, "n2", "T-pay"),
            nudge(4, 179, "n3", "T-pay"),
        ])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])
        self.assertEqual(
            [(s["reason"], s["in"], s["by"]) for s in report["suppressed"]],
            [("not-due", 10200, "n1"), ("not-due", 9600, "n2"), ("not-due", 60, "n3")],
        )
        self.assertIsNone(task(report, "T-pay")["recheck"])
        self.assertFalse(task(report, "T-pay")["overdue"])

    def test_a_deadline_that_passed_owes_exactly_one_recheck(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
            nudge(2, 60, "n", "T-pay"),
        ])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump", "recheck:T-pay"])
        recheck = action(report, "recheck:T-pay")
        self.assertEqual((recheck["status"], recheck["trigger"]), ("open", "event"))
        self.assertEqual(recheck["emitted_by"], "n")
        self.assertEqual(recheck["needs"], ["db-dump"])
        self.assertEqual(recheck["due"], at("10:00"))
        self.assertTrue(task(report, "T-pay")["overdue"])

    def test_a_second_nudge_after_the_deadline_sends_no_second_recheck(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
            nudge(2, 60, "n1", "T-pay"),
            nudge(3, 65, "n2", "T-pay"),
            nudge(4, 70, "n3", "T-pay"),
        ])
        self.assertEqual(keys(report, "recheck"), ["recheck:T-pay"])
        self.assertEqual(
            [(s["reason"], s["key"], s["by"]) for s in report["suppressed"]],
            [("already-rechecked", "recheck:T-pay", "n2"), ("already-rechecked", "recheck:T-pay", "n3")],
        )

    def test_the_recheck_goes_to_the_first_step_of_the_escalation_path(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), ("owner", "lead")),
            nudge(2, 60, "n", "T-pay"),
        ])
        recheck = action(report, "recheck:T-pay")
        self.assertEqual((recheck["to"], recheck["escalation"]), ("owner", ["owner", "lead"]))
        self.assertNotIn("defect", recheck)

    def test_the_material_satisfies_the_recheck_and_queues_the_task(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
            nudge(2, 60, "n", "T-pay"),
            material(3, 90, "m", "team-dba", "db-dump"),
        ])
        self.assertEqual(action(report, "recheck:T-pay")["status"], "satisfied")
        self.assertEqual(action(report, "recheck:T-pay")["closed_by"], "m")
        self.assertEqual(report["open"], ["requeue:T-pay"])
        self.assertIsNone(task(report, "T-pay")["recheck"])

    def test_a_material_that_arrives_exactly_at_the_deadline_owes_no_recheck(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
            material(2, 60, "m", "team-dba", "db-dump"),
        ])
        self.assertEqual(keys(report, "recheck"), [])

    def test_a_block_that_is_already_overdue_owes_its_recheck_at_once(self):
        report = blocks.decide([
            block(1, 60, "b", "T-pay", "team-dba", ["db-dump"], at("09:30")),
        ])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump", "recheck:T-pay"])
        recheck = action(report, "recheck:T-pay")
        self.assertEqual((recheck["trigger"], recheck["emitted_by"]), ("event", "b"))
        self.assertTrue(task(report, "T-pay")["overdue"])


class TheEscalationPath(unittest.TestCase):
    def test_a_block_without_an_escalation_path_holds_the_task_and_is_a_defect(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), escalation=None),
        ])
        self.assertEqual(report["counts"]["rejected"], 0)
        self.assertEqual(task(report, "T-pay")["state"], "blocked")
        self.assertEqual(task(report, "T-pay")["defect"], "no-escalation-path")
        self.assertEqual(
            [(d["task"], d["what"], d["by"]) for d in report["defects"]],
            [("T-pay", "no-escalation-path", "b")],
        )
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])

    def test_an_empty_escalation_path_is_the_same_defect_as_a_missing_one(self):
        missing = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), escalation=None),
        ])
        empty = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), escalation=()),
        ])
        self.assertEqual(missing, empty)

    def test_the_recheck_without_a_path_names_nobody_and_still_goes_out(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), escalation=None),
            nudge(2, 60, "n", "T-pay"),
        ])
        recheck = action(report, "recheck:T-pay")
        self.assertEqual((recheck["status"], recheck["to"]), ("open", None))
        self.assertEqual(recheck["escalation"], [])
        self.assertEqual(recheck["defect"], "no-escalation-path")
        self.assertEqual(report["open"], ["ask:team-dba:db-dump", "recheck:T-pay"])


class Release(unittest.TestCase):
    def test_material_from_another_party_unblocks_nothing(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "other-team", "db-dump"),
        ])
        self.assertEqual(keys(report, "requeue"), [])
        self.assertEqual(task(report, "T-pay")["state"], "blocked")
        self.assertEqual(task(report, "T-pay")["waiting_for"], ["db-dump"])
        self.assertEqual(report["materials"][0]["needed_by"], [])

    def test_a_material_nobody_asked_for_is_a_fact_and_unblocks_nothing(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "team-dba", "db-dump-backup"),
        ])
        self.assertEqual(report["counts"]["accepted"], 2)
        self.assertEqual(keys(report, "requeue"), [])
        self.assertEqual(report["materials"][0]["needed_by"], [])

    def test_no_task_is_ever_queued_while_a_material_it_lacks_is_missing(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            engine = blocks.Engine()
            for event in stream["events"]:
                engine.feed(event)
                for entry in engine.actions:
                    if entry["kind"] != "requeue" or entry["status"] != "pending":
                        continue
                    record = engine.blocks[entry["task"]]
                    for item in record["needs"]:
                        self.assertIn(
                            (record["blocker"], item), engine.arrived,
                            "%s: %s was queued without %s" % (name, entry["task"], item),
                        )

    def test_a_requeue_is_emitted_only_after_a_material_event_or_a_block(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            kinds = {event.get("id"): event.get("kind") for event in stream["events"]}
            for entry in blocks.decide(stream["events"], now=stream.get("now"))["actions"]:
                if entry["kind"] != "requeue":
                    continue
                self.assertIn(
                    kinds.get(entry["emitted_by"]), ("material", "block"),
                    "%s: %s was queued by %r" % (name, entry["key"], entry["emitted_by"]),
                )


class OrderAndRepeats(unittest.TestCase):
    def test_a_block_restated_under_another_id_asks_nothing_twice(self):
        first = block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00"))
        again = dict(first, seq=2, id="b-again")
        report = blocks.decide([first, again])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])
        self.assertEqual(report["audit"][1]["effects"], [{"effect": "bound-again", "task": "T-pay"}])

    def test_a_block_restated_after_the_material_changes_nothing(self):
        first = block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00"))
        report = blocks.decide([
            first,
            material(2, 30, "m", "team-dba", "db-dump"),
            dict(first, seq=3, id="b-again", at=clock(40)),
        ])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump", "requeue:T-pay"])
        self.assertEqual(report["revoked"], [])
        self.assertEqual(report["counts"]["rejected"], 0)

    def test_a_block_restated_with_its_materials_in_another_order_is_another_block(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "vendor-kyc", ["kyc-report", "creds"], at("12:00")),
            block(2, 5, "b2", "T-pay", "vendor-kyc", ["creds", "kyc-report"], at("12:00")),
        ])
        self.assertEqual(rejected(report), [(2, "b2", "conflict")])
        self.assertEqual(task(report, "T-pay")["needs"], ["kyc-report", "creds"])
        self.assertEqual(keys(report), ["ask:vendor-kyc:creds", "ask:vendor-kyc:kyc-report"])

    def test_a_redelivered_event_is_refused_and_changes_nothing(self):
        first = block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00"))
        once = blocks.decide([first])
        twice = blocks.decide([first, dict(first)])
        self.assertEqual(rejected(twice), [(1, "b", "duplicate-seq")])
        self.assertEqual(twice["actions"], once["actions"])
        self.assertEqual(twice["tasks"], once["tasks"])

    def test_a_reused_event_id_is_refused(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "b", "team-dba", "db-dump"),
        ])
        self.assertEqual(rejected(report), [(2, "b", "duplicate-id")])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])

    def test_a_repeated_sequence_number_carried_by_another_event_is_refused(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            nudge(1, 5, "n", "T-pay"),
        ])
        self.assertEqual(rejected(report), [(1, "n", "duplicate-seq")])
        self.assertEqual(report["suppressed"], [])

    def test_a_backwards_sequence_number_is_refused_and_changes_nothing(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(3, 20, "m", "team-dba", "db-dump"),
            nudge(2, 10, "n", "T-pay"),
        ])
        self.assertEqual(rejected(report), [(2, "n", "seq-regression")])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump", "requeue:T-pay"])

    def test_a_backwards_timestamp_is_refused_even_when_the_number_advances(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 20, "m", "team-dba", "db-dump"),
            nudge(3, 10, "n", "T-pay"),
        ])
        self.assertEqual(rejected(report), [(3, "n", "time-regression")])
        self.assertEqual(keys(report), ["ask:team-dba:db-dump", "requeue:T-pay"])

    def test_a_material_delivered_twice_queues_the_task_once(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m1", "team-dba", "db-dump"),
            material(3, 31, "m2", "team-dba", "db-dump"),
        ])
        self.assertEqual(keys(report, "requeue"), ["requeue:T-pay"])
        self.assertEqual(len(report["materials"]), 1)
        self.assertEqual(
            report["audit"][2]["effects"],
            [{"effect": "already-arrived", "blocker": "team-dba", "material": "db-dump", "of": "m1"}],
        )

    def test_a_nudge_for_a_task_whose_block_never_arrived_is_refused(self):
        report = blocks.decide([nudge(1, 0, "n", "T-ledger")])
        self.assertEqual(rejected(report), [(1, "n", "missing-reference")])
        self.assertEqual(report["actions"], [])

    def test_a_nudge_for_a_task_that_is_no_longer_blocked_is_refused(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "team-dba", "db-dump"),
            nudge(3, 40, "n", "T-pay"),
        ])
        self.assertEqual(rejected(report), [(3, "n", "conflict")])
        self.assertEqual(report["suppressed"], [])

    def test_a_second_block_on_a_blocked_task_is_refused(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            block(2, 5, "b2", "T-pay", "vendor-kyc", ["kyc-report"], at("13:00")),
        ])
        self.assertEqual(rejected(report), [(2, "b2", "conflict")])
        self.assertEqual(task(report, "T-pay")["blocker"], "team-dba")
        self.assertEqual(keys(report), ["ask:team-dba:db-dump"])

    def test_a_missing_sequence_number_is_reported_and_never_releases(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
            nudge(3, 20, "n", "T-pay"),
        ])
        self.assertEqual(report["gaps"], [{"after": 1, "before": 3}])
        self.assertEqual(keys(report, "requeue"), [])
        self.assertEqual(task(report, "T-pay")["state"], "blocked")

    def test_the_sequence_number_of_a_refused_event_still_counts_as_seen(self):
        events = [
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump", "creds"], at("12:00")),
            material(2, 20, "m1", "team-dba", "db-dump"),
            material(5, 10, "m2", "team-dba", "creds"),
        ]
        report = blocks.decide(events)
        self.assertEqual(rejected(report), [(5, "m2", "time-regression")])
        # 5 arrived, so the gap the report shows is 2 → 5 and not 2 → 3: the gap does not depend
        # on whether an event was applied.
        self.assertEqual(report["gaps"], [{"after": 2, "before": 5}])
        self.assertEqual(keys(report, "requeue"), [])
        # No accepted event overtook 5, so the host can deliver it again with a sound timestamp.
        again = blocks.decide(events[:2] + [dict(events[2], at=clock(25))])
        self.assertEqual(again["counts"]["rejected"], 0)
        self.assertEqual(keys(again, "requeue"), ["requeue:T-pay"])
        self.assertEqual(again["gaps"], [{"after": 2, "before": 5}])

    def test_a_refused_event_never_changes_a_decision(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            report = blocks.decide(stream["events"], now=stream.get("now"))
            kept = [
                event
                for event, entry in zip(stream["events"], report["audit"])
                if entry["outcome"] == "accepted"
            ]
            again = blocks.decide(kept, now=stream.get("now"))
            for field in ("actions", "open", "tasks", "suppressed", "defects", "materials",
                          "revoked"):
                self.assertEqual(
                    again[field], report[field],
                    "%s: dropping the refused events changed %s" % (name, field),
                )

    def test_malformed_events_are_refused_with_their_reason(self):
        good = block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00"))
        cases = [
            ("not an object", ["nope"], "malformed"),
            ("no seq", [{k: v for k, v in good.items() if k != "seq"}], "malformed"),
            ("a seq that is not an integer", [dict(good, seq="1")], "malformed"),
            ("no id", [{k: v for k, v in good.items() if k != "id"}], "malformed"),
            ("an unknown kind", [dict(good, kind="deploy")], "malformed"),
            ("a timestamp without a timezone", [dict(good, at="2026-05-04T09:00:00")], "malformed"),
            ("an unknown origin", [dict(good, origin="guessed")], "malformed"),
            ("a task that is not a name", [dict(good, task="T pay")], "malformed"),
            ("a blocker that is not a name", [dict(good, blocker="team:dba")], "malformed"),
            ("no needs", [{k: v for k, v in good.items() if k != "needs"}], "malformed"),
            ("needs that are not a list", [dict(good, needs="db-dump")], "malformed"),
            ("an empty needs", [dict(good, needs=[])], "malformed"),
            ("a need that is not a name", [dict(good, needs=["db dump"])], "malformed"),
            ("a need listed twice", [dict(good, needs=["db-dump", "db-dump"])], "malformed"),
            ("no due", [{k: v for k, v in good.items() if k != "due"}], "malformed"),
            ("a due that is not a timestamp", [dict(good, due="noon")], "malformed"),
            ("an escalation that is not a list", [dict(good, escalation="owner")], "malformed"),
            ("an escalation step that is not a name", [dict(good, escalation=["the owner"])],
             "malformed"),
            ("an escalation step listed twice", [dict(good, escalation=["owner", "owner"])],
             "malformed"),
            ("a material without a blocker",
             [ev(1, clock(0), "m", "material", material="db-dump")], "malformed"),
            ("a material that is not a name",
             [ev(1, clock(0), "m", "material", blocker="team-dba", material="db dump")],
             "malformed"),
            ("a nudge without a task", [ev(1, clock(0), "n", "nudge")], "malformed"),
        ]
        for label, events, reason in cases:
            report = blocks.decide(events)
            self.assertEqual(report["counts"]["rejected"], 1, label)
            self.assertEqual(report["rejected"][0]["reason"], reason, label)
            self.assertTrue(report["rejected"][0]["detail"], label)
            self.assertEqual(report["actions"], [], label)
            self.assertEqual(report["tasks"], [], label)

    def test_every_refusal_reason_is_one_the_report_names(self):
        for name in FIXTURE_NAMES:
            for entry in blocks.decide(fixture(name)["events"])["rejected"]:
                self.assertIn(entry["reason"], REASONS)


class BlockedAgain(unittest.TestCase):
    def test_a_task_blocked_again_loses_its_pending_requeue(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "team-dba", "db-dump"),
            block(3, 40, "b2", "T-pay", "vendor-kyc", ["kyc-report"], at("13:00")),
        ])
        requeue = action(report, "requeue:T-pay")
        self.assertEqual((requeue["status"], requeue["reason"]), ("revoked", "reblocked"))
        self.assertEqual(
            [(r["key"], r["reason"], r["by"]) for r in report["revoked"]],
            [("requeue:T-pay", "reblocked", "b2")],
        )
        self.assertEqual(report["open"], ["ask:vendor-kyc:kyc-report"])
        self.assertEqual(task(report, "T-pay")["state"], "blocked")
        self.assertIsNone(task(report, "T-pay")["requeue"])

    def test_the_second_recheck_of_a_task_carries_the_attempt_in_its_key(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("09:20")),
            nudge(2, 20, "n1", "T-pay"),
            material(3, 30, "m", "team-dba", "db-dump"),
            block(4, 40, "b2", "T-pay", "vendor-kyc", ["kyc-report"], at("10:00"), ("lead",)),
            nudge(5, 60, "n2", "T-pay"),
        ])
        self.assertEqual(keys(report, "recheck"), ["recheck:T-pay", "recheck:T-pay#2"])
        self.assertEqual(action(report, "recheck:T-pay#2")["attempt"], 2)
        self.assertEqual(action(report, "recheck:T-pay#2")["to"], "lead")

    def test_the_second_requeue_of_a_task_carries_the_attempt_in_its_key(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m1", "team-dba", "db-dump"),
            block(3, 40, "b2", "T-pay", "vendor-kyc", ["kyc-report"], at("13:00")),
            material(4, 50, "m2", "vendor-kyc", "kyc-report"),
        ])
        self.assertEqual(keys(report, "requeue"), ["requeue:T-pay", "requeue:T-pay#2"])
        self.assertEqual(action(report, "requeue:T-pay")["status"], "revoked")
        self.assertEqual(report["open"], ["requeue:T-pay#2"])

    def test_a_new_block_that_needs_nothing_does_not_take_the_requeue_back(self):
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("12:00")),
            material(2, 30, "m", "team-dba", "db-dump"),
            block(3, 40, "b2", "T-pay", "team-dba", ["db-dump"], at("14:00"), ("lead",)),
        ])
        self.assertEqual(keys(report, "requeue"), ["requeue:T-pay"])
        self.assertEqual(report["revoked"], [])
        self.assertEqual(task(report, "T-pay")["state"], "queued")
        self.assertEqual(task(report, "T-pay")["due"], at("14:00"))


class KeysAndClock(unittest.TestCase):
    def test_action_keys_are_the_same_for_the_same_events(self):
        stream = fixture("synthetic-cross-task")["events"]
        self.assertEqual(blocks.dump(blocks.decide(stream)), blocks.dump(blocks.decide(stream)))

    def test_the_keys_of_independent_blocks_do_not_depend_on_the_order_they_arrived_in(self):
        one = block(1, 0, "b1", "T-pay", "team-dba", ["db-dump"], at("12:00"))
        two = block(2, 5, "b2", "T-ledger", "vendor-kyc", ["kyc-report"], at("13:00"))
        first = blocks.decide([one, two])
        second = blocks.decide([dict(two, seq=1, at=clock(0)), dict(one, seq=2, at=clock(5))])
        self.assertEqual(sorted(keys(first)), sorted(keys(second)))
        for report in (first, second):
            self.assertEqual(
                sorted(keys(report, "ask")),
                ["ask:team-dba:db-dump", "ask:vendor-kyc:kyc-report"],
            )
            self.assertEqual(action(report, "ask:team-dba:db-dump")["tasks"], ["T-pay"])
            self.assertEqual(action(report, "ask:vendor-kyc:kyc-report")["tasks"], ["T-ledger"])

    def test_the_report_is_byte_identical_for_the_same_events(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            first = blocks.dump(blocks.decide(stream["events"], now=stream.get("now")))
            second = blocks.dump(blocks.decide(stream["events"], now=stream.get("now")))
            self.assertEqual(first, second, name)

    def test_the_report_of_one_engine_is_the_same_when_it_is_asked_twice(self):
        stream = fixture("counter-due-recheck")
        engine = blocks.Engine()
        for event in stream["events"]:
            engine.feed(event)
        self.assertEqual(engine.report(stream["now"]), engine.report(stream["now"]))

    def test_the_clock_is_fixed_and_no_wall_clock_is_read(self):
        source = open(os.path.join(ROOT, "blocks.py"), "r", encoding="utf-8").read()
        tree = ast.parse(source)
        imported = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imported.update(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                imported.add(node.module)
        self.assertEqual(imported, {"__future__", "argparse", "json", "re", "sys", "datetime"})
        for node in ast.walk(tree):
            if isinstance(node, ast.Attribute):
                self.assertNotIn(node.attr, ("time", "monotonic"))
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
                # `args.now` is the fixed clock the caller passed; `datetime.now()` is the wall.
                self.assertNotIn(node.func.attr, ("now", "utcnow", "today"))
        report = blocks.decide([
            block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00")),
        ], now=at("11:00"))
        self.assertEqual(report["as_of"], at("11:00"))
        self.assertEqual(action(report, "ask:team-dba:db-dump")["open_for"], 7200)

    def test_the_report_dated_by_the_fixed_clock_owes_the_recheck_no_event_reached(self):
        events = [block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"), ("owner", "lead"))]
        before = blocks.decide(events, now=at("09:59"))
        self.assertEqual(keys(before, "recheck"), [])
        after = blocks.decide(events, now=at("10:00"))
        self.assertEqual(keys(after, "recheck"), ["recheck:T-pay"])
        recheck = action(after, "recheck:T-pay")
        self.assertEqual((recheck["trigger"], recheck["emitted_by"], recheck["emitted_seq"]),
                         ("clock", None, None))
        self.assertEqual(recheck["emitted_at"], at("10:00"))
        self.assertEqual(before["actions"][0]["key"], after["actions"][0]["key"])

    def test_without_a_clock_a_stream_that_never_reached_the_deadline_owes_nothing(self):
        report = blocks.decide([block(1, 0, "b", "T-pay", "team-dba", ["db-dump"], at("10:00"))])
        self.assertEqual(report["as_of"], at("09:00"))
        self.assertEqual(keys(report, "recheck"), [])
        self.assertEqual(blocks.decide([])["as_of"], None)

    def test_a_bad_clock_is_refused(self):
        with self.assertRaises(blocks.Rejected) as caught:
            blocks.decide([], now="tomorrow")
        self.assertEqual(caught.exception.reason, "malformed")


class ReadOnly(unittest.TestCase):
    def test_the_fold_reads_nothing_and_starts_nothing(self):
        stream = fixture("counter-reblock")

        def refuse(*args, **kwargs):
            raise AssertionError("the fold opened a file or started a process")

        with mock.patch.object(builtins, "open", refuse), \
                mock.patch.object(os, "open", refuse), \
                mock.patch.object(subprocess, "Popen", refuse), \
                mock.patch.object(subprocess, "run", refuse), \
                mock.patch.object(os, "system", refuse):
            report = blocks.decide(stream["events"], now=stream.get("now"))
        self.assertEqual(keys(report, "recheck"), ["recheck:T-pay", "recheck:T-pay#2"])

    def test_the_cli_replays_a_file_and_reads_standard_input_and_writes_nothing(self):
        stream = fixture("synthetic-one-block")
        path = os.path.join(replay.FIXTURES, "synthetic-one-block.json")
        with tempfile.TemporaryDirectory() as scratch:
            home = os.path.join(scratch, "home")
            os.makedirs(home)
            fake = os.path.join(scratch, "harness")
            with open(fake, "w", encoding="utf-8") as handle:
                handle.write("#!/bin/sh\necho called >> %s\n" % os.path.join(scratch, "called"))
            os.chmod(fake, 0o755)
            environment = dict(os.environ)
            environment["HARNESS_HOME"] = home
            environment["PATH"] = scratch + os.pathsep + environment.get("PATH", "")
            before = sorted(os.listdir(scratch))
            for arguments, stdin in (
                (["replay", path], None),
                (["replay", "-", "--text"], json.dumps(stream["events"])),
                (["replay", path, "--now", at("23:00")], None),
                ([], None),
            ):
                done = subprocess.run(
                    [sys.executable, "-B", os.path.join(ROOT, "blocks.py")] + arguments,
                    input=stdin, capture_output=True, text=True, cwd=scratch, env=environment,
                )
                self.assertEqual(done.returncode, 0, done.stderr)
                if arguments and "--text" not in arguments:
                    self.assertEqual(
                        json.loads(done.stdout),
                        blocks.decide(stream["events"],
                                      now=at("23:00") if "--now" in arguments else None),
                    )
                else:
                    self.assertTrue(done.stdout)
            self.assertEqual(sorted(os.listdir(scratch)), before)
            self.assertFalse(os.path.exists(os.path.join(scratch, "called")))
            self.assertEqual(os.listdir(home), [])

    def test_the_cli_says_what_is_wrong_with_a_stream_it_cannot_read(self):
        done = subprocess.run(
            [sys.executable, "-B", os.path.join(ROOT, "blocks.py"), "replay", "-"],
            input="{not json", capture_output=True, text=True,
        )
        self.assertEqual(done.returncode, 2)
        self.assertIn("error:", done.stderr)


class TheFixtures(unittest.TestCase):
    def test_every_fixture_matches_its_expectation(self):
        runs = replay.run()
        self.assertEqual([run["name"] for run in runs], FIXTURE_NAMES)
        for run in runs:
            self.assertEqual(run["problems"], [], run["name"])

    def test_the_results_file_is_what_the_fixtures_give(self):
        recorded = open(replay.RESULTS, "r", encoding="utf-8").read()
        self.assertEqual(recorded, blocks.dump(replay.results_of(replay.run())) + "\n")

    def test_the_fixtures_cover_every_rule_they_claim_to(self):
        seen = set()
        for report in all_reports():
            seen.update(a["status"] for a in report["actions"])
            seen.update(r["reason"] for r in report["rejected"])
            seen.update(s["reason"] for s in report["suppressed"])
            seen.update(d["what"] for d in report["defects"])
        self.assertEqual(seen, STATUSES | REASONS | {"not-due", "already-rechecked",
                                                    "no-escalation-path"})

    def test_the_audit_holds_one_entry_per_event(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            report = blocks.decide(stream["events"], now=stream.get("now"))
            self.assertEqual(len(report["audit"]), len(stream["events"]), name)
            self.assertEqual(report["counts"]["events"], len(stream["events"]), name)
            self.assertEqual(
                report["counts"]["accepted"] + report["counts"]["rejected"],
                len(stream["events"]), name,
            )

    def test_the_text_page_names_every_open_action_and_refusal(self):
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            report = blocks.decide(stream["events"], now=stream.get("now"))
            page = blocks.render(report)
            for key in report["open"]:
                self.assertIn(key, page, name)
            for entry in report["rejected"]:
                self.assertIn(entry["reason"], page, name)
            for entry in report["suppressed"]:
                self.assertIn(entry["task"], page, name)

    def test_the_protocol_agrees_with_the_code(self):
        with open(os.path.join(ROOT, "protocol.json"), "r", encoding="utf-8") as handle:
            protocol = json.load(handle)
        self.assertEqual(protocol["implementation"], blocks.IMPLEMENTATION)
        self.assertEqual(protocol["schema"], "harness.rec04.protocol/v1")
        self.assertEqual(blocks.REPORT_SCHEMA, "harness.rec04.report/v1")
        self.assertEqual(set(protocol["rejections"]), REASONS)
        self.assertEqual(set(protocol["statuses"]), STATUSES)
        self.assertEqual(sorted(protocol["expected_before_running"]), FIXTURE_NAMES)
        self.assertEqual(set(protocol["events"]), set(blocks.KINDS))
        formula = protocol["action_key"]
        self.assertEqual(
            formula["ask"].replace("<blocker>", "team-dba").replace("<material>", "db-dump"),
            blocks.ask_base("team-dba", "db-dump"),
        )
        self.assertEqual(formula["recheck"].replace("<task>", "T-pay"), blocks.recheck_base("T-pay"))
        self.assertEqual(formula["requeue"].replace("<task>", "T-pay"), blocks.requeue_base("T-pay"))
        self.assertEqual(blocks.key_for("recheck:T-pay", 1), "recheck:T-pay")
        self.assertEqual(blocks.key_for("recheck:T-pay", 2), "recheck:T-pay#2")
        # Every reason the code can refuse with is one the protocol names.
        source = open(os.path.join(ROOT, "blocks.py"), "r", encoding="utf-8").read()
        raised = set()
        for node in ast.walk(ast.parse(source)):
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) \
                    and node.func.id == "Rejected" and node.args \
                    and isinstance(node.args[0], ast.Constant):
                raised.add(node.args[0].value)
        self.assertEqual(raised, REASONS)

    def test_the_samples_hold_no_private_data(self):
        address = re.compile(r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b")
        digest = re.compile(r"\b[0-9a-f]{16,}\b")
        home = re.compile(r"(?<![\w.])/(?:Users|home)/[\w.-]+/")
        texts = []
        for name in FIXTURE_NAMES:
            path = os.path.join(replay.FIXTURES, name + ".json")
            texts.append((path, open(path, "r", encoding="utf-8").read()))
        texts.append((replay.RESULTS, open(replay.RESULTS, "r", encoding="utf-8").read()))
        texts.append((os.path.join(ROOT, "protocol.json"),
                      open(os.path.join(ROOT, "protocol.json"), "r", encoding="utf-8").read()))
        for path, text in texts:
            self.assertIsNone(address.search(text), path)
            self.assertIsNone(digest.search(text), path)
            self.assertIsNone(home.search(text), path)
        for name in FIXTURE_NAMES:
            stream = fixture(name)
            self.assertEqual(stream["provenance"]["kind"], "synthetic", name)
            report = blocks.decide(stream["events"], now=stream.get("now"))
            for event, entry in zip(stream["events"], report["audit"]):
                self.assertEqual(event.get("origin"), "synthetic", name)
                if entry["outcome"] != "accepted":
                    continue  # a counterexample carries names that are not names, on purpose
                for field in ("task", "blocker", "material"):
                    if field in event:
                        self.assertTrue(blocks.NAME.match(event[field]), (name, field))


def flatten(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from flatten(item)
        else:
            yield item


def main():
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    total = 0
    failed = 0
    skipped = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        name = case.id().split(".")[-1]
        if result.skipped:
            skipped += 1
            print("skip - %s: %s" % (name, result.skipped[0][1].strip().splitlines()[-1]))
            continue
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    ran = total - skipped
    print("rec04 tests: %d/%d passed%s" % (ran - failed, ran,
                                           (" (%d skipped)" % skipped) if skipped else ""))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
