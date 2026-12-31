#!/usr/bin/env python3
"""REC-05 (#423) tests: the read-only, replayable scheduling decisions of `schedule.py`.

What the tests hold the scheduler to:
  * merging — the same work from several tasks is one unit and one slot, a task that asks twice
    is counted once, a merged unit waits for every requester's prerequisites, a withdrawal
    leaves the others alone, a finished unit reopens for a later requester;
  * damage — the harm observed on the tasks a unit serves and on the tasks stuck behind it,
    each task once, never the label; a cycle is named and never dispatched;
  * order — damage first, then age, then key; a unit that has waited `promote_after` is
    promoted and from then on outranks every unit that becomes ready later; a blocked unit is
    never dispatched; every adjacent pair says why;
  * concurrency — the plan never exceeds the limit in a closed loop, a host that starts more
    is reported rather than refused, a slot that is never released is flagged and kept;
  * starvation — over a flood of harmed units and over a long mixed run, no unit is overtaken
    once it has been promoted, and the damage-only order is shown to starve the unit the
    aging order dispatches on time;
  * events — out of order, repeated, malformed and dangling events are refused and change
    nothing; a hole in the sequence withholds the plan;
  * the fold reads no clock, opens no file and starts no process; the command line writes
    nothing and never calls `harness`; every fixture matches the expectation written in it.

Run: python3 experiments/rec-05/tests/test_rec05.py
Prints `ok - <name>` lines and a final `rec05 tests: N/N passed` summary.
Standard library Python only (3.9-compatible); no network, no clock, never the real home.
"""
from __future__ import annotations

import ast
import builtins
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

import follow  # noqa: E402
import replay  # noqa: E402
import schedule  # noqa: E402

REASONS = {
    "malformed", "duplicate-seq", "duplicate-id", "seq-regression", "time-regression",
    "missing-reference", "conflict",
}
FIXTURE_NAMES = [
    "counter-concurrency", "counter-deadlock", "counter-duplicate", "counter-explain",
    "counter-failed-attempt", "counter-gap", "counter-label", "counter-merge-prerequisites",
    "counter-merge-revision", "counter-merge-same-task", "counter-merge-withdraw",
    "counter-missing-event", "counter-out-of-order", "counter-stale-slot", "counter-starvation",
    "synthetic-basic", "synthetic-blocked-behind",
]
SCENARIO_NAMES = ["burst", "flood"]
STATE_KEYS = {
    "ready": {"key", "what", "scope", "state", "state_since", "state_for", "tasks", "requests",
              "requires", "attempt", "failures", "damage", "starts", "ready_since", "waiting",
              "lane", "rank", "decision", "first_started_at", "ahead", "behind", "reasons"},
    "blocked": {"key", "what", "scope", "state", "state_since", "state_for", "tasks", "requests",
                "requires", "attempt", "failures", "damage", "starts", "cycle", "decision",
                "waiting_for", "reasons"},
    "running": {"key", "what", "scope", "state", "state_since", "state_for", "tasks", "requests",
                "requires", "attempt", "failures", "damage", "starts", "decision", "started_at",
                "first_started_at", "running_for", "orphaned", "stale", "over_limit", "reasons"},
    "done": {"key", "what", "scope", "state", "state_since", "state_for", "tasks", "requests",
             "requires", "attempt", "failures", "damage", "starts", "decision", "started_at",
             "first_started_at", "finished_at", "result", "reasons"},
    "withdrawn": {"key", "what", "scope", "state", "state_since", "state_for", "tasks", "requests",
                  "requires", "attempt", "failures", "damage", "starts", "decision", "started_at",
                  "first_started_at", "finished_at", "result", "reasons"},
}
TOP_KEYS = {
    "schema", "as_of", "policy", "withheld", "gaps", "counts", "origins", "dispatch", "deferred",
    "running", "over_limit", "units", "merges", "duplicates", "rejected", "audit",
}


# --- building streams ---------------------------------------------------------------------------


def clock(minute):
    return schedule.format_moment(datetime(2026, 1, 5, 8, 0, tzinfo=timezone.utc) + timedelta(minutes=minute))


def ev(seq, minute, ident, kind, **fields):
    event = {"seq": seq, "at": clock(minute), "id": ident, "kind": kind}
    event.update(fields)
    return event


def req(seq, minute, ident, task, what, scope, **fields):
    return ev(seq, minute, ident, "request", task=task, what=what, scope=dict(scope), **fields)


def harm(seq, minute, ident, task, severity, **fields):
    return ev(seq, minute, ident, "harm", task=task, severity=severity, **fields)


def unit_of(report, key):
    return next(unit for unit in report["units"] if unit["key"] == key)


def order_of(report):
    return [unit["key"] for unit in report["units"] if unit["state"] == "ready"]


def rejected_reasons(report):
    return [entry["reason"] for entry in report["rejected"]]


def flood_world(arrivals, every=20):
    """One unit with no damage at 08:00, then `arrivals` units with damage 5, one every `every`
    minutes. The first harmed unit arrives just before the unit with no damage."""
    world = []
    seq = 0
    for index in range(arrivals):
        seq += 1
        world.append(req(seq, every * index, "r%d" % index, "T-h%d" % index, "fix", {"item": "H%d" % index}))
        seq += 1
        world.append(harm(seq, every * index, "h%d" % index, "T-h%d" % index, 5))
        if index == 0:
            seq += 1
            world.append(req(seq, 0, "r-low", "T-low", "tidy", {"item": "L"}, priority="P3"))
    return world


def mixed_world(steps=160):
    """A long run under contention: requests arrive faster than one slot finishes them, most of
    them with harm already in force, with prerequisites, facts that come and go, harm that
    changes or is cleared, and the odd unit that waits for itself. From a fixed generator."""
    state = 20260105

    def pick(bound):
        """A 32-bit xorshift, the same on every machine and every Python: a fixed run, not noise."""
        nonlocal state
        state ^= (state << 13) & 0xFFFFFFFF
        state ^= state >> 17
        state ^= (state << 5) & 0xFFFFFFFF
        return (state >> 3) % bound

    world = []
    minute = 0
    seq = 0
    keys = []
    tasks = []
    for _ in range(steps):
        minute += 1 + pick(30)
        roll = pick(100)
        if roll < 35 or not keys:
            seq += 1
            task = "T-%d" % seq
            key = "work:item=%d" % seq
            requires = []
            if pick(11) == 0:
                requires.append(key)  # a host that makes a unit wait for itself: a deadlock
            for _ in range(pick(2)):  # no prerequisite, or one: another unit's work, or a merge
                other = keys[pick(len(keys))] if (pick(3) == 0 and keys) else "merge:web#%d" % (1 + pick(5))
                if other not in requires:
                    requires.append(other)
            world.append(req(seq, minute, "e%d" % seq, task, "work", {"item": str(seq)}, requires=requires))
            keys.append(key)
            tasks.append(task)
            if pick(10) < 7:  # most work arrives with harm already in force
                seq += 1
                world.append(harm(seq, minute, "e%d" % seq, task, 1 + pick(5)))
        elif roll < 60:
            seq += 1
            world.append(harm(seq, minute, "e%d" % seq, tasks[pick(len(tasks))], 1 + pick(5)))
        elif roll < 68:
            seq += 1
            world.append(ev(seq, minute, "e%d" % seq, "cleared", task=tasks[pick(len(tasks))]))
        elif roll < 88:
            seq += 1
            ref = keys[pick(len(keys))] if pick(5) == 0 else "merge:web#%d" % (1 + pick(5))
            world.append(ev(seq, minute, "e%d" % seq, "satisfied" if pick(5) else "unsatisfied", ref=ref))
    return world


def scenario(name):
    return replay.load_scenario(os.path.join(replay.SCENARIOS, name + ".json"))


# --- merging ------------------------------------------------------------------------------------


class MergingTests(unittest.TestCase):
    def test_a_request_with_nothing_to_wait_for_is_ready_at_once(self):
        report = schedule.decide([req(1, 0, "e1", "T-1", "verify-deploy", {"env": "prod"})])
        self.assertEqual(report["schema"], "harness.rec05.plan/v1")
        self.assertEqual(report["as_of"], clock(0))
        self.assertEqual(set(report), TOP_KEYS)
        unit = unit_of(report, "verify-deploy:env=prod")
        self.assertEqual(set(unit), STATE_KEYS["ready"])
        self.assertEqual(
            (unit["state"], unit["ready_since"], unit["waiting"], unit["decision"], unit["rank"]),
            ("ready", clock(0), 0, "dispatch", 1),
        )
        self.assertEqual((unit["tasks"], unit["requires"], unit["attempt"]), (["T-1"], [], 0))
        self.assertEqual(report["dispatch"][0]["key"], "verify-deploy:env=prod")
        self.assertEqual(report["counts"]["units"], 1)
        self.assertEqual(report["audit"][0]["effects"][0]["effect"], "requested")

    def test_a_request_that_waits_for_a_fact_is_blocked_until_the_fact_arrives(self):
        events = [
            req(1, 0, "e1", "T-1", "accept", {"task": "T-1"}, requires=["merge:web#12"]),
            ev(2, 10, "e2", "satisfied", ref="merge:web#12"),
        ]
        before = schedule.decide(events[:1])
        self.assertEqual(before["dispatch"], [])
        unit = unit_of(before, "accept:task=T-1")
        self.assertEqual(set(unit), STATE_KEYS["blocked"])
        self.assertEqual(unit["state"], "blocked")
        self.assertEqual(unit["waiting_for"], [{"ref": "merge:web#12", "by": "fact", "unit": None}])
        self.assertEqual(unit["state_for"], 0)
        after = schedule.decide(events)
        unit = unit_of(after, "accept:task=T-1")
        self.assertEqual((unit["state"], unit["ready_since"], unit["waiting"]), ("ready", clock(10), 0))
        self.assertEqual(after["audit"][1]["effects"],
                         [{"effect": "satisfied", "ref": "merge:web#12", "changed": True},
                          {"effect": "ready", "key": "accept:task=T-1"}])

    def test_a_fact_taken_back_blocks_the_unit_again_and_the_wait_restarts(self):
        events = [
            req(1, 0, "e1", "T-1", "accept", {"task": "T-1"}, requires=["deploy:prod:web@r1"]),
            ev(2, 10, "e2", "satisfied", ref="deploy:prod:web@r1"),
            ev(3, 20, "e3", "unsatisfied", ref="deploy:prod:web@r1"),
            ev(4, 30, "e4", "satisfied", ref="deploy:prod:web@r1"),
        ]
        self.assertEqual(unit_of(schedule.decide(events[:2]), "accept:task=T-1")["ready_since"], clock(10))
        taken_back = schedule.decide(events[:3])
        self.assertEqual(unit_of(taken_back, "accept:task=T-1")["state"], "blocked")
        self.assertEqual(taken_back["dispatch"], [])
        self.assertEqual(taken_back["audit"][2]["effects"],
                         [{"effect": "unsatisfied", "ref": "deploy:prod:web@r1", "changed": True},
                          {"effect": "blocked", "key": "accept:task=T-1", "waiting_for": ["deploy:prod:web@r1"]}])
        again = unit_of(schedule.decide(events), "accept:task=T-1")
        self.assertEqual((again["state"], again["ready_since"]), ("ready", clock(30)))

    def test_the_key_is_what_and_every_scope_field_in_a_fixed_order(self):
        self.assertEqual(schedule.unit_key("a", {"y": "2", "x": "1"}), "a:x=1,y=2")
        self.assertEqual(schedule.unit_key("verify-deploy", {"sha": "r1", "env": "prod", "repo": "web"}),
                         "verify-deploy:env=prod,repo=web,sha=r1")
        for key in ("a:x=1,y=2", "verify-deploy:env=prod,repo=web,sha=r1"):
            what, scope = schedule.read_key(key)
            self.assertEqual(schedule.unit_key(what, scope), key)
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "verify-deploy", {"env": "prod", "repo": "web", "sha": "r1"}),
            req(2, 1, "e2", "T-2", "verify-deploy", {"sha": "r1", "repo": "web", "env": "prod"}),
        ])
        self.assertEqual(report["counts"]["units"], 1)
        self.assertEqual(report["counts"]["merged"], 1)
        self.assertEqual(unit_of(report, "verify-deploy:env=prod,repo=web,sha=r1")["tasks"], ["T-1", "T-2"])

    def test_the_same_work_from_two_tasks_is_one_unit_and_one_slot(self):
        events = [
            req(1, 0, "e1", "T-1", "verify-deploy", {"env": "prod"}),
            req(2, 1, "e2", "T-2", "verify-deploy", {"env": "prod"}),
            req(3, 2, "e3", "T-3", "review", {"pr": "7"}),
            req(4, 3, "e4", "T-4", "review", {"pr": "8"}),
        ]
        report = schedule.decide(events, policy={"max_concurrent": 2})
        self.assertEqual(report["counts"]["units"], 3)
        # Four requests, two slots: the two requests for one check share a slot.
        self.assertEqual([entry["key"] for entry in report["dispatch"]],
                         ["verify-deploy:env=prod", "review:pr=7"])
        self.assertEqual(report["deferred"], ["review:pr=8"])
        self.assertEqual(report["merges"], [{
            "key": "verify-deploy:env=prod", "event": "e2", "task": "T-2", "seq": 2,
            "at": clock(1), "with": ["T-1"], "tasks": 2,
        }])
        self.assertEqual(report["audit"][1]["effects"][0]["merged_with"], ["T-1"])
        self.assertEqual(unit_of(report, "verify-deploy:env=prod")["requests"][1]["task"], "T-2")

    def test_the_same_task_asking_twice_is_counted_once(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, priority="P1"),
            req(2, 1, "e2", "T-1", "a", {"item": "1"}, priority="P0"),
            harm(3, 2, "e3", "T-1", 3),
        ])
        unit = unit_of(report, "a:item=1")
        self.assertEqual(unit["tasks"], ["T-1"])
        self.assertEqual(unit["damage"]["total"], 3)
        self.assertEqual(len(unit["requests"]), 1)
        self.assertEqual(unit["requests"][0]["priority"], "P1")
        self.assertEqual(report["counts"]["merged"], 0)
        self.assertEqual(report["duplicates"], [{
            "key": "a:item=1", "event": "e2", "task": "T-1", "seq": 2, "at": clock(1),
            "label": "P0", "kept_label": "P1",
        }])
        self.assertEqual(report["audit"][1]["effects"],
                         [{"effect": "requested-again", "key": "a:item=1", "task": "T-1", "relabeled": True}])

    def test_a_second_request_with_other_prerequisites_is_refused(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            req(2, 1, "e2", "T-1", "a", {"item": "1"}, requires=["merge:api#7"]),
            ev(3, 2, "e3", "withdraw", task="T-1", what="a", scope={"item": "1"}),
            req(4, 3, "e4", "T-1", "a", {"item": "1"}, requires=["merge:api#7"]),
        ]
        report = schedule.decide(events)
        self.assertEqual(rejected_reasons(report), ["conflict"])
        self.assertEqual(report["rejected"][0]["seq"], 2)
        self.assertIn("withdraw it first", report["rejected"][0]["detail"])
        self.assertEqual(unit_of(report, "a:item=1")["requires"], ["merge:api#7"])
        self.assertEqual(len(unit_of(report, "a:item=1")["requests"]), 2)
        self.assertEqual(report["counts"]["accepted"], 3)

    def test_a_merged_unit_waits_for_every_requesters_prerequisites(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            req(2, 1, "e2", "T-2", "a", {"item": "1"}, requires=["merge:api#7"]),
            ev(3, 2, "e3", "satisfied", ref="merge:web#12"),
            ev(4, 3, "e4", "satisfied", ref="merge:api#7"),
        ]
        early = schedule.decide(events[:3])
        self.assertEqual(early["dispatch"], [])
        self.assertEqual(unit_of(early, "a:item=1")["waiting_for"],
                         [{"ref": "merge:api#7", "by": "fact", "unit": None}])
        late = schedule.decide(events)
        self.assertEqual(unit_of(late, "a:item=1")["ready_since"], clock(3))
        self.assertEqual(unit_of(late, "a:item=1")["requires"], ["merge:api#7", "merge:web#12"])
        # A requester that leaves takes its prerequisite with it.
        left = schedule.decide(events[:2] + [ev(3, 2, "e3", "withdraw", task="T-2", what="a", scope={"item": "1"})])
        self.assertEqual(unit_of(left, "a:item=1")["state"], "blocked")
        self.assertEqual(unit_of(left, "a:item=1")["requires"], ["merge:web#12"])

    def test_withdrawing_one_of_two_requesters_keeps_the_unit(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "a", {"item": "1"}),
            harm(3, 2, "e3", "T-1", 4),
            harm(4, 3, "e4", "T-2", 1),
            ev(5, 4, "e5", "withdraw", task="T-1", what="a", scope={"item": "1"}),
        ])
        unit = unit_of(report, "a:item=1")
        self.assertEqual((unit["state"], unit["tasks"], unit["damage"]["total"]), ("ready", ["T-2"], 1))
        self.assertEqual([request["status"] for request in unit["requests"]], ["withdrawn", "active"])
        self.assertEqual(report["audit"][4]["effects"],
                         [{"effect": "withdrawn", "key": "a:item=1", "task": "T-1", "left": 1}])
        self.assertEqual(report["counts"]["merged"], 1)

    def test_withdrawing_the_last_requester_withdraws_a_ready_unit_and_a_new_one_brings_it_back(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "withdraw", task="T-1", what="a", scope={"item": "1"}),
            req(3, 2, "e3", "T-2", "a", {"item": "1"}),
        ]
        gone = schedule.decide(events[:2])
        unit = unit_of(gone, "a:item=1")
        self.assertEqual(set(unit), STATE_KEYS["withdrawn"])
        self.assertEqual((unit["state"], unit["decision"], unit["tasks"]), ("withdrawn", "withdrawn", []))
        self.assertEqual(gone["dispatch"], [])
        self.assertEqual(gone["counts"]["withdrawn"], 1)
        back = unit_of(schedule.decide(events), "a:item=1")
        self.assertEqual((back["state"], back["ready_since"], back["tasks"]), ("ready", clock(2), ["T-2"]))
        self.assertEqual(schedule.decide(events)["merges"], [])

    def test_withdrawing_the_last_requester_while_it_runs_orphans_it(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "start", key="a:item=1"),
            ev(3, 2, "e3", "withdraw", task="T-1", what="a", scope={"item": "1"}),
        ]
        report = schedule.decide(events)
        unit = unit_of(report, "a:item=1")
        self.assertEqual(set(unit), STATE_KEYS["running"])
        self.assertEqual((unit["state"], unit["orphaned"], unit["tasks"]), ("running", True, []))
        self.assertEqual(report["running"], ["a:item=1"])
        self.assertTrue(any("中止" in reason for reason in unit["reasons"]))
        self.assertEqual(report["audit"][2]["effects"][-1], {"effect": "orphaned", "key": "a:item=1"})
        # The host aborts it: the slot comes back, and nobody was served.
        finished = schedule.decide(events + [ev(4, 3, "e4", "done", key="a:item=1", result="aborted")])
        self.assertEqual(unit_of(finished, "a:item=1")["state"], "withdrawn")
        self.assertEqual(finished["running"], [])

    def test_a_new_request_for_a_finished_unit_reopens_it_as_a_later_attempt(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "start", key="a:item=1"),
            ev(3, 2, "e3", "done", key="a:item=1"),
            req(4, 30, "e4", "T-2", "a", {"item": "1"}),
        ]
        finished = unit_of(schedule.decide(events[:3]), "a:item=1")
        self.assertEqual(set(finished), STATE_KEYS["done"])
        self.assertEqual([request["status"] for request in finished["requests"]], ["served"])
        self.assertEqual(finished["tasks"], [])
        report = schedule.decide(events)
        unit = unit_of(report, "a:item=1")
        self.assertEqual((unit["state"], unit["ready_since"], unit["tasks"], unit["attempt"]),
                         ("ready", clock(30), ["T-2"], 1))
        self.assertEqual(unit["first_started_at"], clock(1))
        self.assertEqual([request["status"] for request in unit["requests"]], ["served", "active"])
        self.assertEqual(report["audit"][3]["effects"][0]["reopened"], True)
        self.assertEqual(report["merges"], [])
        again = schedule.decide(events + [ev(5, 31, "e5", "start", key="a:item=1")])
        self.assertEqual(unit_of(again, "a:item=1")["attempt"], 2)

    def test_a_withdrawal_of_a_served_or_unknown_request_is_refused(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "start", key="a:item=1"),
            ev(3, 2, "e3", "done", key="a:item=1"),
            ev(4, 3, "e4", "withdraw", task="T-1", what="a", scope={"item": "1"}),
            ev(5, 4, "e5", "withdraw", task="T-9", what="a", scope={"item": "1"}),
            ev(6, 5, "e6", "withdraw", task="T-1", what="a", scope={"item": "1"}),
        ])
        self.assertEqual(rejected_reasons(report), ["conflict", "missing-reference", "conflict"])
        self.assertEqual(unit_of(report, "a:item=1")["state"], "done")


# --- damage -------------------------------------------------------------------------------------


class DamageTests(unittest.TestCase):
    def test_damage_is_the_harm_observed_not_the_label(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, priority="P0"),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}, priority="P3"),
            harm(3, 2, "e3", "T-2", 4, evidence="refunds are failing"),
            harm(4, 3, "e4", "T-1", 1),
        ])
        self.assertEqual(order_of(report), ["b:item=2", "a:item=1"])
        unit = unit_of(report, "b:item=2")
        self.assertEqual(unit["damage"], {
            "total": 4, "direct": 4, "inherited": 0, "no_harm": [],
            "sources": [{"task": "T-2", "severity": 4, "role": "requester", "at": clock(2),
                         "evidence": "refunds are failing"}],
        })
        self.assertEqual(unit_of(report, "a:item=1")["ahead"], {"key": "b:item=2", "because": "more-damage"})
        self.assertEqual(unit_of(report, "b:item=2")["behind"], {"key": "a:item=1", "because": "more-damage"})

    def test_damage_counts_a_task_once_however_many_units_it_touches(self):
        # T-1 asks for `a`, and also for `b`, which waits behind `a`: its harm is counted once.
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-1", "b", {"item": "2"}, requires=["a:item=1"]),
            harm(3, 2, "e3", "T-1", 3),
        ])
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 3)
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["inherited"], 0)
        self.assertEqual(unit_of(report, "b:item=2")["damage"]["total"], 3)
        self.assertEqual(unit_of(report, "b:item=2")["damage"]["inherited"], 0)
        self.assertEqual(len(unit_of(report, "a:item=1")["damage"]["sources"]), 1)

    def test_a_later_harm_observation_replaces_the_earlier_one(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            harm(2, 1, "e2", "T-1", 2),
            harm(3, 2, "e3", "T-1", 4),
        ])
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 4)
        self.assertEqual(report["audit"][2]["effects"], [{"effect": "harm", "task": "T-1", "severity": 4, "was": 2}])
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["sources"][0]["at"], clock(2))

    def test_clearing_harm_takes_the_damage_away(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            harm(3, 2, "e3", "T-1", 5),
            ev(4, 3, "e4", "cleared", task="T-1"),
        ]
        self.assertEqual(order_of(schedule.decide(events[:3])), ["a:item=1", "b:item=2"])
        report = schedule.decide(events)
        self.assertEqual(order_of(report), ["a:item=1", "b:item=2"])
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 0)
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["no_harm"], ["T-1"])
        self.assertEqual(report["audit"][3]["effects"], [{"effect": "cleared", "task": "T-1", "was": 5}])
        # Clearing harm that is not there is accepted and changes nothing.
        again = schedule.decide(events + [ev(5, 4, "e5", "cleared", task="T-2")])
        self.assertEqual(again["audit"][4]["effects"], [{"effect": "cleared", "task": "T-2", "was": 0}])
        self.assertEqual(again["rejected"], [])

    def test_damage_flows_to_the_units_that_block_the_harmed_task(self):
        # a blocks b and c; both block d. The harm on T-4 reaches `a` once, through b.
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}, requires=["a:item=1"]),
            req(3, 2, "e3", "T-3", "c", {"item": "3"}, requires=["a:item=1"]),
            req(4, 3, "e4", "T-4", "d", {"item": "4"}, requires=["b:item=2", "c:item=3"]),
            harm(5, 4, "e5", "T-1", 1),
            harm(6, 5, "e6", "T-2", 2),
            harm(7, 6, "e7", "T-4", 4),
        ])
        a = unit_of(report, "a:item=1")
        self.assertEqual((a["damage"]["total"], a["damage"]["direct"], a["damage"]["inherited"]), (7, 1, 6))
        self.assertEqual(
            [(source["task"], source["severity"], source["role"], source.get("unit"),
              source.get("blocked_by"), source.get("depth")) for source in a["damage"]["sources"]],
            [("T-1", 1, "requester", None, None, None),
             ("T-2", 2, "blocked-behind", "b:item=2", "a:item=1", 1),
             ("T-4", 4, "blocked-behind", "d:item=4", "b:item=2", 2)],
        )
        self.assertEqual(a["damage"]["no_harm"], ["T-3"])
        self.assertEqual(unit_of(report, "b:item=2")["damage"]["total"], 6)
        self.assertEqual(unit_of(report, "c:item=3")["damage"]["total"], 4)
        self.assertEqual(unit_of(report, "d:item=4")["damage"]["total"], 4)
        self.assertEqual([entry["key"] for entry in report["dispatch"]], ["a:item=1"])
        self.assertTrue(any("T-4:4" in reason and "b:item=2" in reason for reason in a["reasons"]))

    def test_a_cycle_is_reported_and_never_dispatched(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["b:item=2"]),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}, requires=["a:item=1"]),
            req(3, 2, "e3", "T-3", "c", {"item": "3"}, requires=["c:item=3"]),
            harm(4, 3, "e4", "T-1", 3),
        ])
        self.assertEqual([entry["key"] for entry in report["dispatch"]], [])
        a, b, c = (unit_of(report, key) for key in ("a:item=1", "b:item=2", "c:item=3"))
        self.assertEqual(a["cycle"], ["a:item=1", "b:item=2", "a:item=1"])
        self.assertEqual(b["cycle"], ["b:item=2", "a:item=1", "b:item=2"])
        self.assertEqual(c["cycle"], ["c:item=3", "c:item=3"])
        self.assertEqual((a["damage"]["total"], b["damage"]["total"]), (3, 3))
        self.assertEqual(b["damage"]["sources"][0]["blocked_by"], "b:item=2")
        for unit in (a, b, c):
            self.assertEqual(unit["decision"], "blocked")
            self.assertTrue(any("死锁" in reason for reason in unit["reasons"]), unit["reasons"])
        # Breaking the cycle lets both go.
        opened = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["b:item=2"]),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            ev(3, 2, "e3", "satisfied", ref="b:item=2"),
            harm(4, 3, "e4", "T-1", 3),
        ])
        self.assertEqual([entry["key"] for entry in opened["dispatch"]], ["a:item=1", "b:item=2"])
        self.assertEqual(unit_of(opened, "a:item=1")["state"], "ready")
        self.assertNotIn("cycle", unit_of(opened, "a:item=1"))

    def test_a_unit_behind_a_running_unit_still_inherits_its_damage(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}, requires=["a:item=1"]),
            harm(3, 2, "e3", "T-2", 5),
            ev(4, 3, "e4", "start", key="a:item=1"),
            ev(5, 4, "e5", "done", key="a:item=1"),
        ]
        running = schedule.decide(events[:4])
        self.assertEqual(unit_of(running, "a:item=1")["damage"]["total"], 5)
        self.assertEqual(unit_of(running, "b:item=2")["waiting_for"],
                         [{"ref": "a:item=1", "by": "unit", "unit": "a:item=1"}])
        self.assertTrue(any("正在运行" in reason for reason in unit_of(running, "b:item=2")["reasons"]))
        # `done` satisfies nothing: b still waits for the fact, but a no longer produces it.
        finished = schedule.decide(events)
        self.assertEqual(unit_of(finished, "b:item=2")["state"], "blocked")
        self.assertEqual(unit_of(finished, "b:item=2")["waiting_for"],
                         [{"ref": "a:item=1", "by": "fact", "unit": None}])
        self.assertEqual(unit_of(finished, "a:item=1")["damage"]["total"], 0)

    def test_an_unsatisfied_fact_between_two_units_removes_the_blocking_edge(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}, requires=["a:item=1"]),
            harm(3, 2, "e3", "T-2", 5),
            ev(4, 3, "e4", "satisfied", ref="a:item=1"),
        ]
        self.assertEqual(unit_of(schedule.decide(events[:3]), "a:item=1")["damage"]["total"], 5)
        report = schedule.decide(events)
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 0)
        self.assertEqual(unit_of(report, "b:item=2")["state"], "ready")
        self.assertEqual([entry["key"] for entry in report["dispatch"]], ["b:item=2", "a:item=1"])


# --- order --------------------------------------------------------------------------------------


class OrderTests(unittest.TestCase):
    def test_ready_units_are_ordered_by_damage_then_age_then_key(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a1", {"n": "x"}),
            harm(2, 0, "e2", "T-1", 3),
            req(3, 0, "e3", "T-3", "a3", {"n": "x"}),
            req(4, 0, "e4", "T-4", "a4", {"n": "x"}),
            req(5, 5, "e5", "T-2", "a2", {"n": "x"}),
            harm(6, 5, "e6", "T-2", 3),
        ])
        self.assertEqual(order_of(report), ["a1:n=x", "a2:n=x", "a3:n=x", "a4:n=x"])
        self.assertEqual([entry["key"] for entry in report["dispatch"]], ["a1:n=x", "a2:n=x", "a3:n=x"])
        self.assertEqual(report["deferred"], ["a4:n=x"])
        self.assertEqual(unit_of(report, "a1:n=x")["behind"], {"key": "a2:n=x", "because": "older"})
        self.assertEqual(unit_of(report, "a2:n=x")["ahead"], {"key": "a1:n=x", "because": "older"})
        self.assertEqual(unit_of(report, "a2:n=x")["behind"], {"key": "a3:n=x", "because": "more-damage"})
        self.assertEqual(unit_of(report, "a3:n=x")["behind"], {"key": "a4:n=x", "because": "key-order"})
        self.assertEqual((unit_of(report, "a1:n=x")["waiting"], unit_of(report, "a2:n=x")["waiting"]), (300, 0))
        self.assertEqual(unit_of(report, "a4:n=x")["reasons"][-1],
                         "暂缓：3 个空闲槽位给了排在前面的 a1:n=x、a2:n=x、a3:n=x")

    def test_a_unit_that_waited_long_enough_is_promoted_ahead_of_more_damage(self):
        events = [
            req(1, 0, "e1", "T-low", "tidy", {"item": "L"}),
            req(2, 30, "e2", "T-high", "fix", {"item": "H"}),
            harm(3, 31, "e3", "T-high", 5),
        ]
        policy = {"promote_after": 3600}
        before = schedule.decide(events, now=clock(59), policy=policy)
        self.assertEqual(order_of(before), ["fix:item=H", "tidy:item=L"])
        self.assertEqual(unit_of(before, "tidy:item=L")["lane"], "damage")
        self.assertEqual(unit_of(before, "tidy:item=L")["ahead"], {"key": "fix:item=H", "because": "more-damage"})
        after = schedule.decide(events, now=clock(60), policy=policy)
        self.assertEqual(order_of(after), ["tidy:item=L", "fix:item=H"])
        low = unit_of(after, "tidy:item=L")
        self.assertEqual((low["lane"], low["waiting"], low["decision"]), ("promoted", 3600, "dispatch"))
        self.assertEqual(low["behind"], {"key": "fix:item=H", "because": "a-promoted"})
        self.assertEqual(unit_of(after, "fix:item=H")["ahead"], {"key": "tidy:item=L", "because": "a-promoted"})
        self.assertIn("已提升", low["reasons"][2])
        self.assertIn("对方已提升", unit_of(after, "fix:item=H")["reasons"][4])
        self.assertIn("对方的实际损害更大", unit_of(before, "tidy:item=L")["reasons"][4])

    def test_promoted_units_are_ordered_by_age_not_damage(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "old", {"item": "1"}),
            req(2, 10, "e2", "T-2", "newer", {"item": "2"}),
            harm(3, 11, "e3", "T-2", 5),
            req(4, 399, "e4", "T-3", "fresh", {"item": "3"}),
            harm(5, 399, "e5", "T-3", 5),
        ], now=clock(400), policy={"promote_after": 3600})
        self.assertEqual(order_of(report), ["old:item=1", "newer:item=2", "fresh:item=3"])
        self.assertEqual([unit_of(report, key)["lane"] for key in order_of(report)],
                         ["promoted", "promoted", "damage"])
        self.assertEqual(unit_of(report, "old:item=1")["behind"], {"key": "newer:item=2", "because": "older"})
        self.assertEqual(unit_of(report, "newer:item=2")["behind"], {"key": "fresh:item=3", "because": "a-promoted"})
        self.assertEqual(unit_of(report, "fresh:item=3")["ahead"], {"key": "newer:item=2", "because": "a-promoted"})

    def test_promotion_needs_the_full_wait(self):
        events = [req(1, 0, "e1", "T-1", "a", {"item": "1"})]
        for minute, lane in ((0, "damage"), (59, "damage"), (60, "promoted"), (120, "promoted")):
            report = schedule.decide(events, now=clock(minute), policy={"promote_after": 3600})
            self.assertEqual(unit_of(report, "a:item=1")["lane"], lane, minute)
            self.assertEqual(unit_of(report, "a:item=1")["waiting"], minute * 60)
        # With nothing to wait for, every ready unit is promoted at once: age, then key.
        self.assertEqual(unit_of(schedule.decide(events, policy={"promote_after": 0}), "a:item=1")["lane"], "promoted")

    def test_a_blocked_unit_is_never_dispatched_however_harmed(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            harm(2, 1, "e2", "T-1", 5),
            req(3, 2, "e3", "T-2", "b", {"item": "2"}),
        ], policy={"max_concurrent": 1})
        self.assertEqual([entry["key"] for entry in report["dispatch"]], ["b:item=2"])
        blocked = unit_of(report, "a:item=1")
        self.assertEqual((blocked["decision"], blocked["damage"]["total"]), ("blocked", 5))
        self.assertNotIn("rank", blocked)
        self.assertTrue(any("没有请求产出它" in reason for reason in blocked["reasons"]))

    def test_every_adjacent_pair_states_why_it_is_ahead(self):
        events = []
        seq = 0
        plan = [
            (0, "u1", 0), (0, "u2", 3), (5, "u3", 3), (10, "u4", 1), (10, "u5", 0), (10, "u6", 0),
            (200, "u7", 5), (200, "u8", 0), (205, "u9", 4),
        ]
        for minute, name, severity in plan:
            seq += 1
            events.append(req(seq, minute, "r-%s" % name, "T-%s" % name, name, {"n": "x"}))
            if severity:
                seq += 1
                events.append(harm(seq, minute, "h-%s" % name, "T-%s" % name, severity))
        seq += 1
        events.append(ev(seq, 210, "start-u2", "start", key="u2:n=x"))
        report = schedule.decide(events, now=clock(300), policy={"max_concurrent": 4, "promote_after": 12000})
        ready = [unit for unit in report["units"] if unit["state"] == "ready"]
        self.assertEqual(len(ready), 8)
        self.assertEqual([unit["lane"] for unit in ready], ["promoted"] * 5 + ["damage"] * 3)
        for index, unit in enumerate(ready):
            self.assertEqual(unit["rank"], index + 1)
            self.assertEqual(len(unit["reasons"]), 6 if index in (0, len(ready) - 1) else 7)
            self.assertTrue(all(reason for reason in unit["reasons"]))
            ahead = ready[index - 1] if index else None
            behind = ready[index + 1] if index + 1 < len(ready) else None
            self.assertEqual(unit["ahead"], None if ahead is None else
                             {"key": ahead["key"], "because": self.because(ahead, unit)})
            self.assertEqual(unit["behind"], None if behind is None else
                             {"key": behind["key"], "because": self.because(unit, behind)})
            for neighbour in (unit["ahead"], unit["behind"]):
                if neighbour is not None:
                    self.assertIn(neighbour["because"], schedule.BECAUSE)
        self.assertEqual([entry["key"] for entry in report["dispatch"]], [unit["key"] for unit in ready[:3]])
        self.assertEqual(report["deferred"], [unit["key"] for unit in ready[3:]])
        for entry in report["dispatch"]:
            self.assertEqual(entry["why"], unit_of(report, entry["key"])["reasons"])

    @staticmethod
    def because(ahead, behind):
        """The reason the rules give for `ahead` being before `behind`, from the rows alone."""
        if ahead["lane"] != behind["lane"]:
            return "a-promoted"
        if ahead["lane"] == "promoted":
            return "older" if ahead["ready_since"] != behind["ready_since"] else "key-order"
        if ahead["damage"]["total"] != behind["damage"]["total"]:
            return "more-damage"
        if ahead["ready_since"] != behind["ready_since"]:
            return "older"
        return "key-order"

    def test_the_wait_is_measured_on_the_fixed_clock(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 10, "e2", "start", key="a:item=1"),
        ]
        self.assertEqual(unit_of(schedule.decide(events), "a:item=1")["running_for"], 0)
        self.assertEqual(unit_of(schedule.decide(events, now=clock(70)), "a:item=1")["running_for"], 3600)
        # A clock before the last event is not an error; nothing waits a negative time.
        self.assertEqual(unit_of(schedule.decide(events, now=clock(0)), "a:item=1")["running_for"], 0)
        self.assertEqual(schedule.decide([])["as_of"], None)
        self.assertEqual(schedule.decide([])["dispatch"], [])

    def test_running_units_keep_their_slots_and_are_not_offered_again(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            harm(3, 2, "e3", "T-1", 5),
            ev(4, 3, "e4", "start", key="a:item=1"),
        ])
        self.assertEqual(report["running"], ["a:item=1"])
        self.assertEqual([entry["key"] for entry in report["dispatch"]], ["b:item=2"])
        self.assertNotIn("a:item=1", report["deferred"])
        running = unit_of(report, "a:item=1")
        self.assertEqual(running["decision"], "running")
        self.assertNotIn("rank", running)
        self.assertNotIn("lane", running)
        self.assertEqual(running["starts"], [{"seq": 4, "at": clock(3), "ready_since": clock(0), "over_limit": False}])


# --- concurrency --------------------------------------------------------------------------------


class ConcurrencyTests(unittest.TestCase):
    def test_the_plan_never_exceeds_the_limit_in_a_closed_loop(self):
        for name in SCENARIO_NAMES:
            spec = scenario(name)
            run = follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])
            limit = run["report"]["policy"]["max_concurrent"]
            self.assertEqual(run["violations"], [], name)
            for plan in run["plans"]:
                self.assertLessEqual(len(plan["dispatch"]) + len(plan["running"]), limit, name)
            self.assertFalse(run["report"]["withheld"], name)

    def test_a_host_that_starts_more_than_the_limit_is_reported_not_refused(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            req(3, 2, "e3", "T-3", "c", {"item": "3"}),
            ev(4, 3, "e4", "start", key="a:item=1"),
            ev(5, 4, "e5", "start", key="b:item=2"),
            ev(6, 5, "e6", "start", key="c:item=3"),
        ], policy={"max_concurrent": 2})
        self.assertEqual(report["rejected"], [])
        self.assertEqual(report["over_limit"], True)
        self.assertEqual(report["running"], ["a:item=1", "b:item=2", "c:item=3"])
        self.assertEqual(unit_of(report, "c:item=3")["over_limit"], True)
        self.assertEqual(unit_of(report, "a:item=1")["over_limit"], False)
        self.assertTrue(any("超出并发上限" in reason for reason in unit_of(report, "c:item=3")["reasons"]))

    def test_nothing_is_dispatched_while_over_the_limit(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            req(3, 2, "e3", "T-3", "c", {"item": "3"}),
            req(4, 3, "e4", "T-4", "d", {"item": "4"}),
            ev(5, 4, "e5", "start", key="a:item=1"),
            ev(6, 5, "e6", "start", key="b:item=2"),
            ev(7, 6, "e7", "start", key="c:item=3"),
            ev(8, 7, "e8", "done", key="c:item=3"),
            ev(9, 8, "e9", "done", key="a:item=1"),
        ]
        over = schedule.decide(events[:7], policy={"max_concurrent": 2})
        self.assertEqual((over["dispatch"], over["deferred"], over["over_limit"]), ([], ["d:item=4"], True))
        self.assertEqual(unit_of(over, "d:item=4")["reasons"][-1], "暂缓：运行中的单元已超出上限 2（a:item=1、b:item=2、c:item=3）")
        back = schedule.decide(events[:8], policy={"max_concurrent": 2})
        self.assertEqual((back["dispatch"], back["deferred"], back["over_limit"]), ([], ["d:item=4"], False))
        free = schedule.decide(events, policy={"max_concurrent": 2})
        self.assertEqual([entry["key"] for entry in free["dispatch"]], ["d:item=4"])
        self.assertEqual(unit_of(free, "d:item=4")["reasons"][-1], "派发：占 1 个空闲槽位中的第 1 个")

    def test_a_long_running_unit_is_flagged_stale_and_keeps_its_slot(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            ev(3, 2, "e3", "start", key="a:item=1"),
        ]
        policy = {"max_concurrent": 1, "stale_after": 3600}
        fresh = unit_of(schedule.decide(events, now=clock(61), policy=policy), "a:item=1")
        self.assertEqual((fresh["stale"], fresh["running_for"]), (False, 3540))
        stale = unit_of(schedule.decide(events, now=clock(62), policy=policy), "a:item=1")
        self.assertEqual((stale["stale"], stale["running_for"]), (True, 3600))
        self.assertTrue(any("核查" in reason for reason in stale["reasons"]))
        report = schedule.decide(events, now=clock(600), policy=policy)
        self.assertEqual(report["running"], ["a:item=1"])
        self.assertEqual(report["dispatch"], [])

    def test_a_refused_start_leaves_the_unit_as_it_was(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            ev(2, 1, "e2", "start", key="a:item=1"),
            ev(3, 2, "e3", "satisfied", ref="merge:web#12"),
            ev(4, 3, "e4", "start", key="a:item=1"),
            ev(5, 4, "e5", "start", key="a:item=1"),
            ev(6, 5, "e6", "done", key="a:item=1", result="bogus"),
            ev(7, 6, "e7", "done", key="a:item=1"),
            ev(8, 7, "e8", "start", key="a:item=1"),
        ]
        report = schedule.decide(events)
        self.assertEqual(rejected_reasons(report), ["conflict", "conflict", "malformed", "conflict"])
        self.assertEqual([entry["seq"] for entry in report["rejected"]], [2, 5, 6, 8])
        self.assertEqual(unit_of(report, "a:item=1")["state"], "done")
        self.assertEqual(unit_of(report, "a:item=1")["attempt"], 1)


# --- starvation ---------------------------------------------------------------------------------


class StarvationTests(unittest.TestCase):
    def test_no_unit_is_overtaken_once_it_is_promoted(self):
        runs = []
        for name in SCENARIO_NAMES:
            spec = scenario(name)
            runs.append((name, follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])))
        runs.append(("flood-72", follow.follow(flood_world(72), policy={"max_concurrent": 1, "promote_after": 14400})))
        mixed = follow.follow(mixed_world(), policy={"max_concurrent": 1, "promote_after": 7200}, duration=3600)
        runs.append(("mixed-one-slot", mixed))
        runs.append(("mixed-two-slots", follow.follow(mixed_world(), policy={"max_concurrent": 2, "promote_after": 7200},
                                                    duration=3600)))
        for name, run in runs:
            jumps = follow.overtaking(run["report"])
            self.assertEqual([jump for jump in jumps if jump["after_promotion"]], [], name)
            self.assertEqual(run["violations"], [], name)
            self.assertFalse(run["report"]["withheld"], name)
        # A zero would be no evidence at all: the run really does queue units up, promote some,
        # deadlock some and let a later unit go ahead of an earlier one.
        self.assertEqual(len(follow.overtaking(mixed["report"])), 3)
        self.assertGreaterEqual(sum(1 for row in mixed["timeline"] if row["event"] == "start"), 35)
        self.assertGreaterEqual(sum(1 for row in mixed["timeline"] if row.get("lane") == "promoted"), 15)
        self.assertGreaterEqual(sum(1 for unit in mixed["report"]["units"] if unit.get("cycle")), 1)
        self.assertGreaterEqual(sum(1 for plan in mixed["plans"] if plan["deferred"]), 100)

    def test_the_low_damage_unit_starts_when_it_is_promoted(self):
        spec = scenario("flood")
        run = follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])
        low = unit_of(run["report"], "tidy:item=L")
        self.assertEqual(low["starts"][0]["ready_since"], clock(0))
        self.assertEqual(low["first_started_at"], clock(240))  # 08:00 + 4h, the first slot after that
        order = [row["key"] for row in run["timeline"] if row["event"] == "start"]
        self.assertEqual(order[8], "tidy:item=L")
        self.assertEqual(order[:8], ["fix:item=H%d" % index for index in range(8)])
        self.assertEqual(order[9:], ["fix:item=H%d" % index for index in range(8, 24)])

    def test_a_damage_only_order_would_have_starved_it(self):
        # The same scheduler with promotion switched off: the unit with no damage waits for the
        # flood to end. Over a longer flood it waits for as long as the flood lasts.
        world = flood_world(72)  # 24 hours of arrivals, every 20 minutes
        aging = follow.follow(world, policy={"max_concurrent": 1, "promote_after": 14400}, duration=1800)
        damage_only = follow.follow(world, policy={"max_concurrent": 1, "promote_after": 10 ** 9}, duration=1800)
        low_aging = unit_of(aging["report"], "tidy:item=L")
        low_damage_only = unit_of(damage_only["report"], "tidy:item=L")
        last_arrival = schedule.parse_moment(world[-1]["at"])
        self.assertEqual(low_aging["first_started_at"], clock(240))
        self.assertGreater(schedule.parse_moment(low_damage_only["first_started_at"]), last_arrival)
        overtaken = [jump for jump in follow.overtaking(damage_only["report"]) if jump["behind"] == "tidy:item=L"]
        self.assertEqual(len(overtaken), 71)
        aging_overtaken = [jump for jump in follow.overtaking(aging["report"]) if jump["behind"] == "tidy:item=L"]
        self.assertEqual(len(aging_overtaken), 7)

    def test_the_overtakers_are_exactly_the_units_ready_inside_the_window(self):
        spec = scenario("flood")
        run = follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])
        jumps = [jump for jump in follow.overtaking(run["report"]) if jump["behind"] == "tidy:item=L"]
        promote = schedule.parse_moment(clock(240))
        self.assertEqual(len(jumps), 7)
        for jump in jumps:
            ready = schedule.parse_moment(jump["ahead_ready_since"])
            self.assertGreater(ready, schedule.parse_moment(clock(0)))
            self.assertLess(ready, promote)
        window = [event for event in spec["world"]
                  if event["kind"] == "request" and schedule.parse_moment(event["at"]) < promote]
        self.assertEqual(len(window), 13)  # the low unit itself and twelve harmed ones
        self.assertLessEqual(len(jumps), len(window) - 1)

    def test_the_follower_starts_only_what_the_plan_dispatches(self):
        for name in SCENARIO_NAMES:
            spec = scenario(name)
            run = follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])
            offered = {}
            for plan in run["plans"]:
                for key in plan["dispatch"]:
                    offered.setdefault(key, []).append(plan["at"])
            started = [row for row in run["timeline"] if row["event"] == "start"]
            self.assertEqual(len(started), sum(len(keys) for keys in offered.values()), name)
            for row in started:
                self.assertIn(row["key"], offered, name)
                self.assertIn(row["at"], offered[row["key"]], name)
            # Every host event is the scheduler's own view, renumbered into one stream.
            self.assertEqual([event["seq"] for event in run["events"]], list(range(1, len(run["events"]) + 1)))
            self.assertEqual(schedule.decide(run["events"], policy=spec["policy"]), run["report"], name)

    def test_a_failed_attempt_comes_back_and_is_not_starved(self):
        run = follow.follow([req(1, 0, "e1", "T-1", "a", {"item": "1"})],
                            policy={"max_concurrent": 1}, duration=1800,
                            outcomes={"a:item=1": ["failed", "done"]})
        unit = unit_of(run["report"], "a:item=1")
        self.assertEqual(unit["state"], "done")
        self.assertEqual((unit["attempt"], unit["failures"]), (2, 1))
        self.assertEqual([(start["at"], start["ready_since"]) for start in unit["starts"]],
                         [(clock(0), clock(0)), (clock(30), clock(30))])
        self.assertEqual([row["result"] for row in run["timeline"] if row["event"] == "done"], ["failed", "done"])


# --- events -------------------------------------------------------------------------------------


class EventTests(unittest.TestCase):
    def test_a_backwards_sequence_number_is_rejected_and_changes_nothing(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            req(0, 2, "e3", "T-3", "c", {"item": "3"}),
            harm(3, 3, "e4", "T-2", 4),
        ]
        report = schedule.decide(events)
        self.assertEqual(rejected_reasons(report), ["seq-regression"])
        self.assertEqual(report["rejected"][0]["detail"], "seq 0 is before the last accepted seq 2")
        self.assertEqual(report["counts"]["units"], 2)
        fields = ("units", "dispatch", "deferred", "running", "merges", "duplicates")
        before = schedule.decide(events[:2])
        after = schedule.decide(events[:3])  # the event that was refused changes no decision
        self.assertEqual({name: before[name] for name in fields}, {name: after[name] for name in fields})
        self.assertEqual(report["gaps"], [])

    def test_a_backwards_timestamp_is_rejected_even_when_the_number_advances(self):
        report = schedule.decide([
            req(1, 10, "e1", "T-1", "a", {"item": "1"}),
            req(2, 5, "e2", "T-2", "b", {"item": "2"}),
            req(3, 10, "e3", "T-3", "c", {"item": "3"}),
        ])
        self.assertEqual(rejected_reasons(report), ["time-regression"])
        self.assertIn("is before the last accepted event at", report["rejected"][0]["detail"])
        self.assertEqual(report["counts"]["units"], 2)
        # Equal timestamps are in order.
        self.assertEqual(schedule.decide([
            req(1, 10, "e1", "T-1", "a", {"item": "1"}),
            req(2, 10, "e2", "T-2", "b", {"item": "2"}),
        ])["rejected"], [])

    def test_a_repeated_sequence_number_is_rejected_and_a_redelivery_is_idempotent(self):
        first = req(1, 0, "e1", "T-1", "a", {"item": "1"})
        report = schedule.decide([
            first,
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            dict(first),
            req(2, 2, "e3", "T-3", "c", {"item": "3"}),
        ])
        self.assertEqual(rejected_reasons(report), ["duplicate-seq", "duplicate-seq"])
        self.assertIn("the same event again", report["rejected"][0]["detail"])
        self.assertIn("a different event", report["rejected"][1]["detail"])
        second = req(2, 1, "e2", "T-2", "b", {"item": "2"})
        fields = ("units", "dispatch", "deferred", "running", "merges", "duplicates")
        once = schedule.decide([first, second])
        twice = schedule.decide([first, dict(first), second])
        self.assertEqual({name: once[name] for name in fields}, {name: twice[name] for name in fields})
        self.assertEqual(report["counts"]["units"], 2)

    def test_a_reused_event_id_is_rejected(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            harm(2, 1, "e1", "T-1", 5),
            harm(3, 2, "e2", "T-1", 5),
        ])
        self.assertEqual(rejected_reasons(report), ["duplicate-id"])
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 5)

    def test_every_kind_is_refused_when_a_field_is_wrong(self):
        good = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "satisfied", ref="merge:web#12"),
        ]
        broken = [
            "not an object", None, 7, [],
            {"seq": "1", "at": clock(2), "id": "x", "kind": "harm", "task": "T-1", "severity": 1},
            {"seq": True, "at": clock(2), "id": "x", "kind": "harm", "task": "T-1", "severity": 1},
            {"seq": 3, "at": clock(2), "id": " x ", "kind": "harm", "task": "T-1", "severity": 1},
            {"seq": 3, "at": clock(2), "id": "", "kind": "harm", "task": "T-1", "severity": 1},
            {"seq": 3, "at": "2026-01-05 08:10:00", "id": "x", "kind": "harm", "task": "T-1", "severity": 1},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "harm", "task": "T-1", "severity": 1, "origin": "rumour"},
            ev(3, 2, "x", "request", task="T-2", what="b", scope={}),
            ev(3, 2, "x", "request", task="T-2", what="b"),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": "2"}, requires="merge:web#12"),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": "2"}, requires=["merge:web#12", "merge:web#12"]),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": "2"}, requires=["a b"]),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": "2"}, priority="urgent"),
            ev(3, 2, "x", "request", task="T 2", what="b", scope={"item": "2"}),
            ev(3, 2, "x", "request", task="T-2", what="b:c", scope={"item": "2"}),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": "2", "env": "prod:1"}),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"it em": "2"}),
            ev(3, 2, "x", "request", task="T-2", what="b", scope={"item": 2}),
            ev(3, 2, "x", "withdraw", task="T-2", what="b", scope={"item": 2}),
            ev(3, 2, "x", "satisfied", ref="merge web#12"),
            ev(3, 2, "x", "satisfied", ref=12),
            ev(3, 2, "x", "unsatisfied"),
            ev(3, 2, "x", "harm", task="T-1", severity=0),
            ev(3, 2, "x", "harm", task="T-1", severity=6),
            ev(3, 2, "x", "harm", task="T-1", severity="3"),
            ev(3, 2, "x", "harm", task="T-1", severity=3.0),
            ev(3, 2, "x", "harm", task="T-1", severity=3, evidence="two\nlines"),
            ev(3, 2, "x", "harm", task="T-1", severity=3, evidence=""),
            ev(3, 2, "x", "cleared", task="T 1"),
            ev(3, 2, "x", "start", key=""),
            ev(3, 2, "x", "done", key="a:item=1", result="finished"),
        ]
        expected = schedule.decide(good)
        for event in broken:
            report = schedule.decide(good + [event])
            self.assertEqual(rejected_reasons(report), ["malformed"], event)
            self.assertEqual(report["counts"]["accepted"], 2, event)
            self.assertEqual(report["units"], expected["units"], event)
            self.assertEqual(report["dispatch"], expected["dispatch"], event)
        # Fields the scheduler does not know are ignored, not refused.
        extra = schedule.decide(good + [ev(3, 2, "x", "harm", task="T-1", severity=2, estimate=60, note="a note")])
        self.assertEqual(extra["rejected"], [])
        self.assertEqual(unit_of(extra, "a:item=1")["damage"]["total"], 2)
        # An unknown policy setting is a host error, not an event.
        for policy in ({"unknown": 1}, {"max_concurrent": 0}, {"max_concurrent": -1}, {"promote_after": "1"},
                       {"harm_min": 0}, {"harm_max": 0}, "three"):
            with self.assertRaises(ValueError):
                schedule.decide(good, policy=policy)
        self.assertEqual(schedule.decide(good, policy={"max_concurrent": 1, "promote_after": 0})["policy"],
                         {"max_concurrent": 1, "promote_after": 0, "stale_after": 28800, "harm_min": 1, "harm_max": 5})

    def test_a_hole_in_the_sequence_withholds_the_plan(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            harm(4, 3, "e4", "T-2", 3),
            req(5, 4, "e5", "T-3", "c", {"item": "3"}),
        ]
        report = schedule.decide(events)
        self.assertEqual(report["withheld"], True)
        self.assertEqual(report["gaps"], [{"after": 2, "before": 4}])
        self.assertEqual(report["dispatch"], [])
        self.assertEqual(report["deferred"], ["b:item=2", "a:item=1", "c:item=3"])
        self.assertEqual({unit["decision"] for unit in report["units"]}, {"withheld"})
        self.assertTrue(any("缺口" in reason for reason in unit_of(report, "a:item=1")["reasons"]))
        self.assertEqual(report["counts"]["ready"], 3)
        # The same events with the hole filled give the plan.
        filled = schedule.decide(events[:2] + [ev(3, 2, "e3", "satisfied", ref="merge:web#12")] + events[2:])
        self.assertEqual(filled["withheld"], False)
        self.assertEqual([entry["key"] for entry in filled["dispatch"]], ["b:item=2", "a:item=1", "c:item=3"])

    def test_a_refused_event_is_not_a_hole(self):
        report = schedule.decide([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            ev(2, 1, "e2", "bogus"),
            {"seq": 3, "at": clock(2), "id": "e3", "kind": "harm", "task": "T-1", "severity": 9},
            req(4, 3, "e4", "T-2", "b", {"item": "2"}),
            {"id": "e5", "at": clock(4), "kind": "harm", "task": "T-1", "severity": 1},
            req(5, 5, "e6", "T-3", "c", {"item": "3"}),
        ])
        self.assertEqual(rejected_reasons(report), ["malformed", "malformed", "malformed"])
        self.assertEqual(report["rejected"][0]["kind"], "bogus")
        self.assertEqual([entry["seq"] for entry in report["rejected"]], [2, 3, None])
        self.assertEqual(report["gaps"], [])
        self.assertEqual(report["withheld"], False)
        self.assertEqual(report["counts"]["units"], 3)

    def test_a_fact_or_request_restated_under_another_id_changes_nothing(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            ev(2, 1, "e2", "satisfied", ref="merge:web#12"),
            ev(3, 2, "e3", "satisfied", ref="merge:web#12"),
            req(4, 3, "e4", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            harm(5, 4, "e5", "T-1", 2),
            harm(6, 5, "e6", "T-1", 2),
        ]
        report = schedule.decide(events)
        self.assertEqual(report["rejected"], [])
        self.assertEqual(report["counts"]["accepted"], 6)
        self.assertEqual(unit_of(report, "a:item=1")["damage"]["total"], 2)
        self.assertEqual(unit_of(report, "a:item=1")["ready_since"], clock(1))
        self.assertEqual(report["counts"]["duplicates"], 1)
        self.assertEqual(report["audit"][2]["effects"], [{"effect": "satisfied", "ref": "merge:web#12", "changed": False}])

    def test_the_gaps_are_counted_from_the_first_delivered_number(self):
        report = schedule.decide([
            req(40, 0, "e1", "T-1", "a", {"item": "1"}),
            req(41, 1, "e2", "T-2", "b", {"item": "2"}),
            req(45, 2, "e3", "T-3", "c", {"item": "3"}),
        ])
        self.assertEqual(report["gaps"], [{"after": 41, "before": 45}])
        self.assertEqual(report["withheld"], True)


# --- the clock, the fold's purity, determinism ----------------------------------------------------


class ClockAndPurityTests(unittest.TestCase):
    def test_the_clock_is_fixed_and_no_wall_clock_is_read(self):
        class NoWallClock(datetime):
            @classmethod
            def now(cls, tz=None):
                raise AssertionError("the fold read the wall clock")

            @classmethod
            def utcnow(cls):
                raise AssertionError("the fold read the wall clock")

        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 30, "e2", "T-2", "b", {"item": "2"}),
            ev(3, 45, "e3", "start", key="a:item=1"),
        ]
        expected = schedule.decide(events)
        with mock.patch.object(schedule, "datetime", NoWallClock):
            self.assertEqual(schedule.decide(events), expected)
            self.assertEqual(schedule.decide(events, now=clock(90))["as_of"], clock(90))
            self.assertEqual(unit_of(schedule.decide(events, now=clock(90)), "a:item=1")["running_for"], 2700)
        self.assertEqual(unit_of(expected, "a:item=1")["running_for"], 0)

    def test_the_fold_reads_nothing_and_starts_nothing(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["b:item=2"]),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            harm(3, 2, "e3", "T-2", 3),
            ev(4, 3, "e4", "start", key="b:item=2"),
        ]
        expected = schedule.decide(events)
        with mock.patch.object(builtins, "open", side_effect=AssertionError("the fold opened a file")), \
                mock.patch.object(os, "open", side_effect=AssertionError("the fold opened a file")), \
                mock.patch.object(subprocess, "Popen", side_effect=AssertionError("the fold started a process")), \
                mock.patch.object(os, "system", side_effect=AssertionError("the fold started a process")):
            self.assertEqual(schedule.decide(events), expected)
        with open(os.path.join(ROOT, "schedule.py"), "r", encoding="utf-8") as handle:
            tree = ast.parse(handle.read())
        imported = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imported.update(alias.name.split(".")[0] for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                imported.add(node.module.split(".")[0])
        self.assertEqual(imported, {"__future__", "argparse", "collections", "datetime", "json", "re", "sys"})

    def test_the_to_do_list_is_the_plan_without_the_prose(self):
        for path in replay._paths(replay.FIXTURES):
            fixture = replay.load_fixture(path)
            for count in range(len(fixture["events"]) + 1):
                engine = schedule.Engine(fixture.get("policy"))
                for event in fixture["events"][:count]:
                    engine.feed(event)
                report = engine.plan()
                todo = engine.todo()
                where = "%s after %d events" % (fixture["name"], count)
                self.assertEqual(
                    {name: todo[name] for name in ("as_of", "withheld", "running", "deferred", "over_limit")},
                    {name: report[name] for name in ("as_of", "withheld", "running", "deferred", "over_limit")},
                    where,
                )
                self.assertEqual([entry["key"] for entry in todo["dispatch"]],
                                 [entry["key"] for entry in report["dispatch"]], where)
                for entry, full in zip(todo["dispatch"], report["dispatch"]):
                    self.assertEqual({name: entry[name] for name in ("key", "damage", "lane", "waiting")},
                                     {name: full[name] for name in ("key", "damage", "lane", "waiting")}, where)

    def test_the_same_events_give_the_same_report_byte_for_byte(self):
        spec = scenario("burst")
        run = follow.follow(spec["world"], policy=spec["policy"], duration=spec["duration"])
        text = schedule.dump(schedule.decide(run["events"]))
        self.assertEqual(text, schedule.dump(schedule.decide(list(run["events"]))))
        script = (
            "import json, sys; sys.path.insert(0, %r); import schedule; "
            "print(schedule.dump(schedule.decide(json.load(sys.stdin))))" % ROOT
        )
        outputs = set()
        for seed in ("0", "1", "12345"):
            done = subprocess.run([sys.executable, "-B", "-c", script], input=json.dumps(run["events"]),
                                  capture_output=True, text=True, check=True,
                                  env=dict(os.environ, PYTHONHASHSEED=seed))
            outputs.add(done.stdout)
        self.assertEqual(outputs, {text + "\n"})

    def test_the_callers_events_are_not_changed(self):
        events = [
            req(1, 0, "e1", "T-1", "a", {"item": "1"}, requires=["merge:web#12"]),
            req(2, 1, "e2", "T-2", "a", {"item": "1"}),
            harm(3, 2, "e3", "T-1", 3),
            ev(4, 3, "e4", "satisfied", ref="merge:web#12"),
        ]
        before = json.dumps(events, sort_keys=True)
        schedule.decide(events, now=clock(60))
        self.assertEqual(json.dumps(events, sort_keys=True), before)


# --- the fixtures, the scenarios, the recorded results ------------------------------------------


class FixtureTests(unittest.TestCase):
    def test_every_fixture_matches_its_expectation(self):
        runs = [replay.run_fixture(replay.load_fixture(path)) for path in replay._paths(replay.FIXTURES)]
        self.assertEqual([entry["name"] for entry in runs], FIXTURE_NAMES)
        for entry in runs:
            self.assertEqual(entry["problems"], [], entry["name"])
            self.assertEqual(set(entry["report"]), TOP_KEYS, entry["name"])
            for unit in entry["report"]["units"]:
                self.assertEqual(set(unit), STATE_KEYS[unit["state"]], "%s %s" % (entry["name"], unit["key"]))
        self.assertEqual(sum(len(entry["steps"]) for entry in runs), 26)
        self.assertEqual(sum(1 for entry in runs if not entry["steps"]), 9)

    def test_every_scenario_holds(self):
        runs = [replay.run_scenario(replay.load_scenario(path)) for path in replay._paths(replay.SCENARIOS)]
        self.assertEqual([entry["name"] for entry in runs], SCENARIO_NAMES)
        for entry in runs:
            self.assertEqual(entry["problems"], [], entry["name"])
        flood = next(entry for entry in runs if entry["name"] == "flood")
        self.assertEqual(flood["summary"]["order"][8], "tidy:item=L")
        self.assertEqual((flood["summary"]["overtakes"], flood["summary"]["after_promotion"]), (7, 0))

    def test_the_flood_is_what_its_note_says(self):
        spec = scenario("flood")
        requests = [event for event in spec["world"] if event["kind"] == "request"]
        self.assertEqual(len(requests), 25)
        self.assertEqual(len(spec["world"]), 49)
        arrivals = [schedule.parse_moment(event["at"]) for event in requests if event["task"] != "T-low"]
        self.assertEqual([(arrival - arrivals[0]).total_seconds() for arrival in arrivals],
                         [1200 * index for index in range(24)])
        self.assertEqual(spec["policy"], {"max_concurrent": 1, "promote_after": 14400})
        self.assertEqual(spec["duration"], 1800)

    def test_the_recorded_replay_is_what_the_fixtures_give(self):
        with open(replay.RESULTS, "r", encoding="utf-8") as handle:
            recorded = handle.read()
        self.assertEqual(recorded, schedule.dump(replay.results_of(replay.run())) + "\n")
        self.assertEqual(json.loads(recorded)["schema"], "harness.rec05.replay/v1")

    def test_the_policy_file_is_what_the_engine_uses(self):
        with open(replay.POLICY_FILE, "r", encoding="utf-8") as handle:
            text = handle.read()
        policy = json.loads(text)
        self.assertEqual(policy["defaults"], schedule.POLICY)
        self.assertEqual(len(policy["integration_boundaries"]), 8)
        self.assertEqual(len(policy["not_guaranteed"]), 4)
        self.assertEqual(policy["schema"], "harness.rec05.policy/v1")
        with open(replay.RESULTS, "r", encoding="utf-8") as handle:
            recorded = json.load(handle)
        self.assertEqual(recorded["policy"], schedule.POLICY)
        self.assertEqual(recorded["policy_digest"], hashlib.sha256(text.encode("utf-8")).hexdigest())

    def test_no_fixture_carries_an_identifier(self):
        address = re.compile(r"[\w.+-]+@[\w-]+\.[A-Za-z]{2,}")
        home = re.compile(r"/(?:Users|home)/[A-Za-z0-9._-]+")
        digest = re.compile(r"\b[0-9a-f]{16,}\b")
        checked = 0
        for directory in (replay.FIXTURES, replay.SCENARIOS):
            for path in replay._paths(directory):
                with open(path, "r", encoding="utf-8") as handle:
                    text = handle.read()
                for pattern in (address, home, digest):
                    self.assertIsNone(pattern.search(text), "%s: %s" % (path, pattern.pattern))
                checked += 1
        self.assertEqual(checked, len(FIXTURE_NAMES) + len(SCENARIO_NAMES))


# --- the command line ---------------------------------------------------------------------------


def tree(directory):
    found = {}
    for base, _, names in os.walk(directory):
        for name in names:
            path = os.path.join(base, name)
            with open(path, "rb") as handle:
                found[os.path.relpath(path, directory)] = handle.read()
    return found


class CommandLineTests(unittest.TestCase):
    def scratch(self):
        """A directory with a fake `harness` on PATH and a home of its own, and a runner for the CLI."""
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        base = scratch.name
        fake = os.path.join(base, "bin")
        os.makedirs(fake)
        marker = os.path.join(base, "harness-was-called")
        with open(os.path.join(fake, "harness"), "w", encoding="utf-8") as handle:
            handle.write("#!/bin/sh\ntouch %s\n" % marker)
        os.chmod(os.path.join(fake, "harness"), 0o755)
        environment = {
            "PATH": fake + os.pathsep + "/usr/bin:/bin",
            "HARNESS_HOME": os.path.join(base, "home"),
            "HOME": os.path.join(base, "user-home"),
            "LANG": "en_US.UTF-8",
            "PYTHONHASHSEED": "7",
        }

        def run(args, stdin=None):
            return subprocess.run([sys.executable, "-B", os.path.join(ROOT, "schedule.py")] + args,
                                  input=stdin, capture_output=True, text=True, cwd=base, env=environment,
                                  check=False)

        return base, run, marker

    def test_the_cli_replays_a_file_and_reads_standard_input_and_writes_nothing(self):
        base, run, marker = self.scratch()
        events = json.dumps([req(1, 0, "e1", "T-1", "a", {"item": "1"}), harm(2, 1, "e2", "T-1", 3)])
        path = os.path.join(base, "events.json")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(events)
        before = tree(base)
        done = run(["replay", path, "--now", clock(60)])
        self.assertEqual(done.returncode, 0, done.stderr)
        report = json.loads(done.stdout)
        self.assertEqual(report["as_of"], clock(60))
        self.assertEqual(report["dispatch"][0]["waiting"], 3600)
        piped = run(["replay"], stdin=events)
        self.assertEqual(piped.returncode, 0, piped.stderr)
        self.assertEqual(json.loads(piped.stdout)["dispatch"][0]["damage"], 3)
        lines = run(["replay", "--max-concurrent", "1"], stdin="\n".join(
            json.dumps(event) for event in [
                req(1, 0, "e1", "T-1", "a", {"item": "1"}), req(2, 1, "e2", "T-2", "b", {"item": "2"})]))
        self.assertEqual(lines.returncode, 0, lines.stderr)
        self.assertEqual(json.loads(lines.stdout)["deferred"], ["b:item=2"])
        self.assertEqual(tree(base), before)
        self.assertFalse(os.path.exists(marker))

    def test_the_cli_text_page_names_the_dispatch_and_the_reasons(self):
        _, run, _ = self.scratch()
        events = json.dumps([
            req(1, 0, "e1", "T-1", "a", {"item": "1"}),
            req(2, 1, "e2", "T-2", "b", {"item": "2"}),
            harm(3, 2, "e3", "T-2", 4),
            ev(4, 3, "e4", "bogus"),
        ])
        done = run(["replay", "--text"], stdin=events)
        self.assertEqual(done.returncode, 0, done.stderr)
        lines = done.stdout.splitlines()
        self.assertEqual(lines[0], "REC-05 harness.rec05.plan/v1 · as of 2026-01-05T08:02:00Z")
        self.assertEqual(lines[3], "dispatch now: 2")
        self.assertEqual(lines[4], "  1. b:item=2  [damage · damage 4 · waiting 1m00s]")
        self.assertEqual(lines[6], "       实际损害 4 = 直接 4（T-2:4）")
        self.assertEqual(lines[9], "       排在 a:item=1 之前：我的实际损害更大（4 > 0）")
        self.assertEqual(lines[16], "       排在 b:item=2 之后：对方的实际损害更大（4 > 0）")
        self.assertEqual(lines[-2], "rejected events: 1")
        self.assertTrue(lines[-1].startswith("  seq 4 id e4 bogus: malformed — kind must be one of"), lines[-1])


    def test_the_cli_refuses_what_it_cannot_read(self):
        base, run, _ = self.scratch()
        for args, stdin in (
            (["replay"], "{not json"),
            (["replay", "--now", "noon"], "[]"),
            (["replay", "--max-concurrent", "0"], "[]"),
            (["replay", "--promote-after", "-1"], "[]"),
            (["replay", os.path.join(base, "missing.json")], None),
        ):
            done = run(args, stdin=stdin)
            self.assertEqual(done.returncode, 2, (args, stdin))
            self.assertTrue(done.stderr.startswith("error: "), done.stderr)
            self.assertEqual(done.stdout, "")
        usage = run([])
        self.assertEqual(usage.returncode, 0)
        self.assertIn("usage:", usage.stdout)


# --- the replay baseline (#722) ------------------------------------------------------------------


def experiment_tree(directory):
    """Every file under `directory`: its path beside `directory`, its bytes."""
    found = {}
    for base, dirs, names in os.walk(directory):
        dirs[:] = sorted(name for name in dirs if name != "__pycache__")
        for name in sorted(names):
            if name.endswith(".pyc"):
                continue
            path = os.path.join(base, name)
            with open(path, "rb") as handle:
                found[os.path.relpath(path, directory).replace(os.sep, "/")] = handle.read()
    return found


def manifest_document(directory):
    with open(os.path.join(directory, replay.MANIFEST_REL), "r", encoding="utf-8") as handle:
        return json.load(handle)


class ReplayBaselineTests(unittest.TestCase):
    """The guard on the REC-05 replay baseline: a normal replay compares paths and contents and
    fails on any deliberate rewrite, addition or deletion; only `--update <sample>` writes, and
    only the named sample's result."""

    def copy(self):
        """A private copy of the experiment, so a test can tamper with the baseline."""
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        base = os.path.join(scratch.name, "rec-05")
        shutil.copytree(ROOT, base, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        return base

    def replay_run(self, base, args=(), script=None):
        environment = {
            "PATH": "/usr/bin:/bin",
            "HOME": os.path.join(os.path.dirname(base), "user-home"),
            "HARNESS_HOME": os.path.join(os.path.dirname(base), "home"),
            "PYTHONHASHSEED": "7",
        }
        argv = [sys.executable, "-B", "-c", script, base] if script else \
            [sys.executable, "-B", os.path.join(base, "replay.py")] + list(args)
        return subprocess.run(argv, capture_output=True, text=True, cwd=base,
                              env=environment, check=False)

    def test_the_manifest_lists_every_baseline_file_by_its_sha256_and_nothing_else(self):
        files = experiment_tree(ROOT)
        baseline = {rel: data for rel, data in files.items()
                    if rel == "policy.json" or rel.startswith(("fixtures/", "scenarios/", "results/"))
                    and rel != replay.MANIFEST_REL}
        manifest = manifest_document(ROOT)
        self.assertEqual(manifest["schema"], "harness.rec05.baseline/v1")
        self.assertEqual(set(manifest["files"]), set(baseline))
        self.assertEqual(manifest["files"]["policy.json"],
                         hashlib.sha256(files["policy.json"]).hexdigest())
        self.assertEqual(len(manifest["files"]), 21)
        self.assertNotIn(replay.MANIFEST_REL, manifest["files"])

    def test_a_normal_replay_passes_and_writes_nothing(self):
        base = self.copy()
        before = experiment_tree(base)
        done = self.replay_run(base)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(done.stdout.strip().splitlines()[-1].startswith("rec05-replay-ok "), done.stdout)
        self.assertEqual(experiment_tree(base), before)

    def test_a_rewritten_baseline_file_fails_and_names_the_path(self):
        base = self.copy()
        path = os.path.join(base, "fixtures", "counter-starvation.json")
        text = open(path, "r", encoding="utf-8").read()
        open(path, "w", encoding="utf-8").write(text.replace("a unit with no damage waits",
                                                            "a unit with no damage waited"))
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("rec05-replay-failed reason=baseline", done.stderr)
        self.assertIn("changed: fixtures/counter-starvation.json", done.stderr)
        self.assertNotIn("rec05-replay-ok", done.stdout)

    def test_an_added_file_in_the_baseline_fails_and_names_it(self):
        base = self.copy()
        with open(os.path.join(base, "fixtures", "extra.json"), "w", encoding="utf-8") as handle:
            handle.write("{}\n")
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("reason=baseline", done.stderr)
        self.assertIn("added: fixtures/extra.json", done.stderr)

    def test_a_deleted_baseline_file_fails_and_names_it(self):
        base = self.copy()
        os.remove(os.path.join(base, "fixtures", "counter-gap.json"))
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("reason=baseline", done.stderr)
        self.assertIn("deleted: fixtures/counter-gap.json", done.stderr)

    def test_a_renamed_baseline_file_fails_as_deleted_and_added(self):
        base = self.copy()
        os.rename(os.path.join(base, "scenarios", "burst.json"),
                  os.path.join(base, "scenarios", "burst-renamed.json"))
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("deleted: scenarios/burst.json", done.stderr)
        self.assertIn("added: scenarios/burst-renamed.json", done.stderr)

    def test_a_file_rewritten_during_a_normal_replay_fails(self):
        # The Noodle fixture-immutability shape: the baseline is snapshotted before the replay and
        # compared after, so a write that happens while the replay is running is caught too.
        base = self.copy()
        script = (
            "import os, sys; sys.path.insert(0, sys.argv[1]); import replay\n"
            "original = replay.run\n"
            "def run():\n"
            "    result = original()\n"
            "    open(os.path.join(sys.argv[1], 'fixtures', 'counter-gap.json'), 'a').write(' ')\n"
            "    return result\n"
            "replay.run = run\n"
            "raise SystemExit(replay.main([]))\n"
        )
        done = self.replay_run(base, script=script)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("reason=baseline", done.stderr)
        self.assertIn("changed: fixtures/counter-gap.json", done.stderr)

    def test_a_rewritten_recorded_result_fails_without_an_update(self):
        base = self.copy()
        path = os.path.join(base, "results", "replay.json")
        text = open(path, "r", encoding="utf-8").read()
        open(path, "w", encoding="utf-8").write(text.replace('"fixtures": 17', '"fixtures": 16'))
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("reason=baseline", done.stderr)
        self.assertIn("changed: results/replay.json", done.stderr)

    def test_a_changed_code_run_with_a_stale_recorded_result_names_the_result(self):
        base = self.copy()
        path = os.path.join(base, "results", "replay.json")
        text = open(path, "r", encoding="utf-8").read()
        open(path, "w", encoding="utf-8").write(text.replace('"fixtures": 17', '"fixtures": 16'))
        manifest = os.path.join(base, replay.MANIFEST_REL)
        document = manifest_document(base)
        document["files"]["results/replay.json"] = hashlib.sha256(
            open(path, "rb").read()).hexdigest()
        open(manifest, "w", encoding="utf-8").write(json.dumps(document, indent=2) + "\n")
        done = self.replay_run(base)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("reason=stale", done.stderr)
        self.assertIn("results/replay.json", done.stderr)

    def test_the_old_write_flag_is_gone_so_no_flag_rewrites_everything(self):
        base = self.copy()
        before = experiment_tree(base)
        done = self.replay_run(base, ["--write"])
        self.assertEqual(done.returncode, 2)
        self.assertIn("unrecognized arguments: --write", done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_an_update_with_no_selection_changes_nothing(self):
        base = self.copy()
        before = experiment_tree(base)
        missing = self.replay_run(base, ["--update"])
        self.assertEqual(missing.returncode, 2)
        self.assertEqual(experiment_tree(base), before)
        empty = self.replay_run(base, ["--update", ""])
        self.assertNotEqual(empty.returncode, 0)
        self.assertIn("unknown sample: ", empty.stderr)
        self.assertEqual(experiment_tree(base), before)
        clean = self.replay_run(base)
        self.assertEqual(clean.returncode, 0, clean.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_an_update_names_exactly_one_sample(self):
        base = self.copy()
        before = experiment_tree(base)
        done = self.replay_run(base, ["--update", "synthetic-basic", "--update", "counter-gap"])
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("one sample per --update run", done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_an_unknown_sample_fails_and_changes_nothing(self):
        base = self.copy()
        before = experiment_tree(base)
        for name in ("no-such-sample", "*"):
            done = self.replay_run(base, ["--update", name])
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("unknown sample: %s" % name, done.stderr)
            self.assertEqual(experiment_tree(base), before)

    def test_update_only_touches_the_named_sample(self):
        base = self.copy()
        fixture = os.path.join(base, "fixtures", "synthetic-basic.json")
        before_tree = experiment_tree(base)
        before_manifest = manifest_document(base)
        before_results = json.loads(before_tree["results/replay.json"].decode("utf-8"))
        document = json.loads(before_tree["fixtures/synthetic-basic.json"].decode("utf-8"))
        document["provenance"]["note"] = "reworded on purpose for the update test"
        open(fixture, "w", encoding="utf-8").write(json.dumps(document, indent=2, ensure_ascii=False)
                                                  + "\n")
        edited_tree = experiment_tree(base)
        stale = self.replay_run(base)
        self.assertNotEqual(stale.returncode, 0)
        self.assertIn("changed: fixtures/synthetic-basic.json", stale.stderr)
        self.assertEqual(experiment_tree(base), edited_tree)
        done = self.replay_run(base, ["--update", "synthetic-basic"])
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(done.stdout.strip().splitlines()[-1].startswith(
            "rec05-update-ok sample=synthetic-basic "), done.stdout)
        after_tree = experiment_tree(base)
        changed = sorted(rel for rel in set(before_tree) | set(after_tree)
                         if before_tree.get(rel) != after_tree.get(rel))
        self.assertEqual(changed, [
            "fixtures/synthetic-basic.json", "results/baseline.json", "results/replay.json",
        ])
        self.assertEqual(after_tree["fixtures/synthetic-basic.json"],
                         edited_tree["fixtures/synthetic-basic.json"])
        after_results = json.loads(after_tree["results/replay.json"].decode("utf-8"))
        for group in ("fixtures", "scenarios"):
            before_entries = {entry["name"]: entry for entry in before_results[group]}
            after_entries = {entry["name"]: entry for entry in after_results[group]}
            self.assertEqual(set(before_entries), set(after_entries))
            for name in before_entries:
                if name == "synthetic-basic":
                    self.assertEqual(after_entries[name]["provenance"]["note"],
                                     "reworded on purpose for the update test")
                else:
                    self.assertEqual(after_entries[name], before_entries[name], name)
        after_manifest = manifest_document(base)
        moved = sorted(rel for rel in set(before_manifest["files"]) | set(after_manifest["files"])
                       if before_manifest["files"].get(rel) != after_manifest["files"].get(rel))
        self.assertEqual(moved, ["fixtures/synthetic-basic.json", "results/replay.json"])
        ok = self.replay_run(base)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertTrue(ok.stdout.strip().splitlines()[-1].startswith("rec05-replay-ok "))

    def test_update_refuses_when_another_file_changed(self):
        base = self.copy()
        first = os.path.join(base, "fixtures", "synthetic-basic.json")
        second = os.path.join(base, "fixtures", "counter-gap.json")
        for path, needle in ((first, "two tasks ask"), (second, "3")):
            text = open(path, "r", encoding="utf-8").read()
            open(path, "w", encoding="utf-8").write(text.replace(needle, needle + "!", 1))
        before = experiment_tree(base)
        done = self.replay_run(base, ["--update", "synthetic-basic"])
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("changed outside the selected sample synthetic-basic: fixtures/counter-gap.json",
                      done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_update_refuses_an_added_file_outside_the_selection(self):
        base = self.copy()
        with open(os.path.join(base, "fixtures", "notes.txt"), "w", encoding="utf-8") as handle:
            handle.write("extra\n")
        before = experiment_tree(base)
        done = self.replay_run(base, ["--update", "synthetic-basic"])
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("added: fixtures/notes.txt", done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_update_refuses_a_selected_sample_whose_expectation_fails(self):
        base = self.copy()
        path = os.path.join(base, "fixtures", "synthetic-basic.json")
        document = json.loads(open(path, "r", encoding="utf-8").read())
        document["expect"]["withheld"] = not document["expect"]["withheld"]
        open(path, "w", encoding="utf-8").write(json.dumps(document, indent=2, ensure_ascii=False)
                                                  + "\n")
        before = experiment_tree(base)
        done = self.replay_run(base, ["--update", "synthetic-basic"])
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("the selected sample synthetic-basic has expectation problems", done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_update_refuses_when_another_samples_recorded_result_is_stale(self):
        base = self.copy()
        fixture = os.path.join(base, "fixtures", "synthetic-basic.json")
        document = json.loads(open(fixture, "r", encoding="utf-8").read())
        document["provenance"]["note"] = "reworded on purpose"
        open(fixture, "w", encoding="utf-8").write(json.dumps(document, indent=2, ensure_ascii=False)
                                                  + "\n")
        results_path = os.path.join(base, "results", "replay.json")
        results = json.loads(open(results_path, "r", encoding="utf-8").read())
        gap = next(entry for entry in results["fixtures"] if entry["name"] == "counter-gap")
        gap["provenance"]["note"] = "stale"
        open(results_path, "w", encoding="utf-8").write(json.dumps(results, indent=2) + "\n")
        before = experiment_tree(base)
        done = self.replay_run(base, ["--update", "synthetic-basic"])
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("stale result for another sample: counter-gap", done.stderr)
        self.assertEqual(experiment_tree(base), before)

    def test_a_missing_manifest_fails_even_an_update(self):
        base = self.copy()
        os.remove(os.path.join(base, replay.MANIFEST_REL))
        before = experiment_tree(base)
        for args in ([], ["--update", "synthetic-basic"]):
            done = self.replay_run(base, args)
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("results/baseline.json is missing or unreadable", done.stderr)
            self.assertEqual(experiment_tree(base), before)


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
    print("rec05 tests: %d/%d passed%s" % (ran - failed, ran,
                                           (" (%d skipped)" % skipped) if skipped else ""))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
