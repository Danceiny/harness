#!/usr/bin/env python3
"""REC-01 (#419) tests: the read-only, replayable scheduling decisions of `resume.py`.

What the tests hold the engine to:
  * the normal chain — bind, merge, deploy, accept — and a chain over two repositories that waits
    for the last required merge before it asks for any deployment;
  * several required pull requests, of one repository and of two; a deployment that happened
    before the last merge; facts that arrived before the binding; two tasks that share a check;
  * order: a backwards sequence number, a backwards timestamp, a repeated number, a reused id —
    each rejected, each reported, each leaving the decisions exactly as they were;
  * undo: a rollback and a revert take the pending acceptance back and keep the audit; a later
    deployment that moves the environment does the same; an undo of something unseen or
    superseded is refused, as a missing reference or a conflict;
  * a merge the stream lacks never dispatches acceptance;
  * keys: the same events give the same keys, a key is emitted once, a reissue carries `#n`;
  * the fold reads no clock, opens no file and starts no process; the CLI writes nothing and
    never calls `harness`;
  * every fixture matches the expectation written in it; the real samples carry no identifier;
    `desensitize.py` keeps every interval and drops every identifier.

Run: python3 experiments/rec-01/tests/test_rec01.py
Prints `ok - <name>` lines and a final `rec01 tests: N/N passed` summary.
Standard library Python only (3.9-compatible); no network, no clock, never the real home.
"""
from __future__ import annotations

import ast
import builtins
import hashlib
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

import desensitize  # noqa: E402
import replay  # noqa: E402
import resume  # noqa: E402

REASONS = {
    "malformed", "duplicate-seq", "duplicate-id", "seq-regression", "time-regression",
    "missing-reference", "conflict",
}
STATUSES = {"open", "satisfied", "pending", "revoked", "superseded"}
FIXTURE_NAMES = [
    "counter-drift", "counter-duplicate", "counter-missing-event", "counter-out-of-order",
    "counter-rollback", "real-two-repo", "real-two-repo-as-recorded", "synthetic-two-repo",
]


# --- building streams ---------------------------------------------------------------------------


def clock(minute):
    return "2026-04-01T%02d:%02d:00Z" % (9 + minute // 60, minute % 60)


def ev(seq, minute, ident, kind, **fields):
    event = {"seq": seq, "at": clock(minute), "id": ident, "kind": kind}
    event.update(fields)
    return event


def bind(seq, minute, ident, name, requires, owner="lin", env="staging"):
    return ev(seq, minute, ident, "task", task=name, owner=owner, env=env, requires=list(requires))


def merged(seq, minute, ident, repo, pr, sha):
    return ev(seq, minute, ident, "merge", repo=repo, pr=pr, sha=sha)


def deployed(seq, minute, ident, repo, sha, env="staging"):
    return ev(seq, minute, ident, "deploy", env=env, repo=repo, sha=sha)


def reverted(seq, minute, ident, repo, pr, sha):
    return ev(seq, minute, ident, "revert", repo=repo, pr=pr, sha=sha)


def rolled_back(seq, minute, ident, repo, sha, env="staging"):
    return ev(seq, minute, ident, "rollback", env=env, repo=repo, sha=sha)


def chain():
    """One repository, one pull request: bind, merge, deploy."""
    return [
        bind(1, 0, "t1", "T-one", ["api#1"]),
        merged(2, 1, "m1", "api", 1, "a1"),
        deployed(3, 2, "d1", "api", "a1"),
    ]


# --- reading reports ---------------------------------------------------------------------------


def keys(report):
    return [action["key"] for action in report["actions"]]


def action(report, key):
    found = [item for item in report["actions"] if item["key"] == key]
    if len(found) != 1:
        raise AssertionError("%s is %d actions in %s" % (key, len(found), keys(report)))
    return found[0]


def rejected(report):
    return [(item["seq"], item["reason"]) for item in report["rejected"]]


def task_of(report, name):
    found = [task for task in report["tasks"] if task["task"] == name]
    if len(found) != 1:
        raise AssertionError("%s is %d tasks in the report" % (name, len(found)))
    return found[0]


def state(report):
    """What the decisions rest on: everything but the bookkeeping of the stream itself."""
    keep = {name: report[name] for name in ("open", "revoked", "tasks")}
    keep["actions"] = [
        {field: value for field, value in item.items() if field != "open_for"}
        for item in report["actions"]
    ]
    return json.dumps(keep, sort_keys=True, ensure_ascii=False)


def statuses(report):
    return [item["status"] for item in report["actions"]]


_RUNS = []


def all_runs():
    """Every fixture through the engine, once per interpreter."""
    if not _RUNS:
        _RUNS.extend(replay.run())
    return _RUNS


def reports_of():
    return {run["name"]: run["report"] for run in all_runs()}


class Decisions(unittest.TestCase):
    def test_normal_chain_merges_deploys_and_dispatches_acceptance_once(self):
        report = resume.decide(chain())
        accept_key = "accept:T-one:da8bc6a1acce"
        self.assertEqual(keys(report), ["deploy:staging:api@a1", accept_key])
        self.assertEqual(statuses(report), ["satisfied", "pending"])
        self.assertEqual(report["open"], [accept_key])
        check = action(report, "deploy:staging:api@a1")
        self.assertEqual(
            (check["kind"], check["env"], check["repo"], check["sha"], check["tasks"], check["attempt"]),
            ("deploy", "staging", "api", "a1", ["T-one"], 1),
        )
        self.assertEqual(
            (check["emitted_by"], check["emitted_seq"], check["emitted_at"], check["closed_by"]),
            ("m1", 2, clock(1), "d1"),
        )
        accept = action(report, accept_key)
        self.assertEqual(
            (accept["kind"], accept["task"], accept["owner"], accept["env"], accept["rev"]),
            ("accept", "T-one", "lin", "staging", "da8bc6a1acce"),
        )
        self.assertEqual(accept["revisions"], {"api": "a1"})
        self.assertEqual(accept["requires"], ["api#1"])
        self.assertEqual((accept["emitted_by"], accept["emitted_seq"], accept["open_for"]), ("d1", 3, 0))
        task = task_of(report, "T-one")
        self.assertEqual(
            (task["phase"], task["pending_accept"], task["head"], task["running"], task["waiting_for"]),
            ("awaiting-acceptance", accept_key, {"api": "a1"}, {"api": "a1"}, []),
        )
        self.assertEqual(task["assumptions"], [])
        self.assertEqual(report["rejected"], [])
        self.assertEqual(report["counts"], {"events": 3, "accepted": 3, "rejected": 0})
        self.assertEqual(report["as_of"], clock(2))

    def test_two_repositories_wait_for_the_last_required_merge(self):
        events = [
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            merged(3, 2, "m2", "web", 2, "b2"),
            deployed(4, 3, "d1", "api", "a1"),
            deployed(5, 4, "d2", "web", "b2"),
        ]
        first = resume.decide(events[:2])
        self.assertEqual(first["actions"], [])
        self.assertEqual(task_of(first, "T-two")["phase"], "waiting-merges")
        self.assertEqual(
            task_of(first, "T-two")["waiting_for"],
            [{"what": "merge", "ref": "web#2", "repo": "web", "pr": 2, "running": None}],
        )
        merged_both = resume.decide(events[:3])
        self.assertEqual(keys(merged_both), ["deploy:staging:api@a1", "deploy:staging:web@b2"])
        self.assertEqual(merged_both["open"], keys(merged_both))
        self.assertEqual([item["emitted_by"] for item in merged_both["actions"]], ["m2", "m2"])
        half = resume.decide(events[:4])
        self.assertEqual(statuses(half), ["satisfied", "open"])
        self.assertEqual(task_of(half, "T-two")["phase"], "waiting-deploys")
        self.assertEqual(
            task_of(half, "T-two")["waiting_for"],
            [{"what": "deploy", "repo": "web", "sha": "b2", "running": None,
              "action": "deploy:staging:web@b2"}],
        )
        full = resume.decide(events)
        self.assertEqual(full["open"], ["accept:T-two:1a88dc08e00e"])
        self.assertEqual(action(full, "accept:T-two:1a88dc08e00e")["revisions"], {"api": "a1", "web": "b2"})

    def test_a_deployment_before_the_last_merge_needs_no_second_check(self):
        report = resume.decide([
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            deployed(3, 2, "d1", "api", "a1"),
            merged(4, 3, "m2", "web", 2, "b2"),
        ])
        self.assertEqual(keys(report), ["deploy:staging:web@b2"])
        self.assertEqual(action(report, "deploy:staging:web@b2")["emitted_by"], "m2")

    def test_several_required_pull_requests_of_one_repository_take_the_last_merged_revision(self):
        events = [
            bind(1, 0, "t1", "T-stack", ["api#1", "api#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            merged(3, 2, "m2", "api", 2, "a2"),
        ]
        report = resume.decide(events)
        self.assertEqual(keys(report), ["deploy:staging:api@a2"])
        assumptions = task_of(report, "T-stack")["assumptions"]
        self.assertEqual(len(assumptions), 1)
        self.assertIn("api#1, api#2", assumptions[0])
        old = resume.decide(events + [deployed(4, 3, "d1", "api", "a1")])
        self.assertEqual(statuses(old), ["open"])
        self.assertEqual(task_of(old, "T-stack")["waiting_for"][0]["running"], "a1")
        new = resume.decide(events + [deployed(4, 3, "d1", "api", "a2")])
        self.assertEqual(statuses(new), ["satisfied", "pending"])
        self.assertEqual(action(new, new["open"][0])["revisions"], {"api": "a2"})
        # The other order of the same two merges: the last merged one is still the revision.
        other = resume.decide([
            bind(1, 0, "t1", "T-stack", ["api#1", "api#2"]),
            merged(2, 1, "m2", "api", 2, "a2"),
            merged(3, 2, "m1", "api", 1, "a1"),
        ])
        self.assertEqual(keys(other), ["deploy:staging:api@a1"])

    def test_merges_and_deployments_that_arrived_before_the_binding_count(self):
        report = resume.decide([
            merged(1, 0, "m1", "api", 1, "a1"),
            deployed(2, 1, "d1", "api", "a1"),
            bind(3, 2, "t1", "T-late", ["api#1"]),
        ])
        self.assertEqual(keys(report), ["accept:T-late:da8bc6a1acce"])
        self.assertEqual(action(report, "accept:T-late:da8bc6a1acce")["emitted_by"], "t1")

    def test_unrelated_merges_and_deployments_change_nothing(self):
        before = resume.decide(chain())
        after = resume.decide(chain() + [
            merged(4, 3, "m9", "web", 9, "z9"),
            deployed(5, 4, "d9", "web", "z9"),
            deployed(6, 5, "d10", "api", "a1", env="prod"),
        ])
        self.assertEqual(state(after), state(before))
        self.assertEqual(after["counts"]["accepted"], 6)

    def test_two_tasks_that_need_the_same_deployment_share_one_check(self):
        report = resume.decide([
            bind(1, 0, "ta", "T-a", ["api#1"]),
            bind(2, 1, "tb", "T-b", ["api#1"]),
            merged(3, 2, "m1", "api", 1, "a1"),
            deployed(4, 3, "d1", "api", "a1"),
        ])
        self.assertEqual(keys(report), [
            "deploy:staging:api@a1", "accept:T-a:da8bc6a1acce", "accept:T-b:da8bc6a1acce",
        ])
        self.assertEqual(action(report, "deploy:staging:api@a1")["tasks"], ["T-a", "T-b"])
        # A task bound while the check is open joins it instead of asking a second time.
        joined = resume.decide([
            bind(1, 0, "ta", "T-a", ["api#1"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            bind(3, 2, "tb", "T-b", ["api#1"]),
        ])
        self.assertEqual(keys(joined), ["deploy:staging:api@a1"])
        self.assertEqual(action(joined, "deploy:staging:api@a1")["tasks"], ["T-a", "T-b"])

    def test_an_identical_binding_is_a_no_op_and_a_changed_one_is_refused(self):
        report = resume.decide([
            bind(1, 0, "t1", "T-one", ["api#1"]),
            bind(2, 1, "t1b", "T-one", ["api#1"]),
            bind(3, 2, "t1c", "T-one", ["api#1"], env="prod"),
            bind(4, 3, "t1d", "T-one", ["api#2"]),
            bind(5, 4, "t1e", "T-one", ["api#1"], owner="wu"),
        ])
        self.assertEqual(rejected(report), [(3, "conflict"), (4, "conflict"), (5, "conflict")])
        self.assertEqual(report["counts"], {"events": 5, "accepted": 2, "rejected": 3})
        self.assertEqual(report["audit"][1]["effects"], [{"effect": "bound-again", "task": "T-one"}])
        self.assertEqual(task_of(report, "T-one")["env"], "staging")
        self.assertEqual(report["actions"], [])

    def test_a_backwards_sequence_number_is_rejected_and_changes_nothing(self):
        events = [
            bind(5, 0, "t1", "T-one", ["api#1"]),
            merged(6, 1, "m1", "api", 1, "a1"),
            deployed(4, 2, "late", "api", "a1"),
        ]
        report = resume.decide(events)
        self.assertEqual(rejected(report), [(4, "seq-regression")])
        self.assertIn("before the last accepted seq 6", report["rejected"][0]["detail"])
        self.assertEqual(state(report), state(resume.decide(events[:2])))
        self.assertEqual(report["open"], ["deploy:staging:api@a1"])

    def test_a_backwards_timestamp_is_rejected_even_when_the_number_advances(self):
        events = [
            bind(1, 0, "t1", "T-one", ["api#1"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            deployed(3, 0, "early", "api", "a1"),
        ]
        report = resume.decide(events)
        self.assertEqual(rejected(report), [(3, "time-regression")])
        self.assertIn(clock(0), report["rejected"][0]["detail"])
        self.assertIn(clock(1), report["rejected"][0]["detail"])
        self.assertEqual(state(report), state(resume.decide(events[:2])))

    def test_equal_timestamps_are_in_order(self):
        report = resume.decide([
            bind(1, 0, "t1", "T-one", ["api#1"]),
            merged(2, 0, "m1", "api", 1, "a1"),
            deployed(3, 0, "d1", "api", "a1"),
        ])
        self.assertEqual(report["rejected"], [])
        self.assertEqual(report["open"], ["accept:T-one:da8bc6a1acce"])

    def test_a_repeated_sequence_number_is_rejected_and_a_redelivery_is_idempotent(self):
        first = chain()[:2]
        report = resume.decide(first + [
            dict(first[1]),
            deployed(2, 2, "other", "api", "a1"),
        ])
        self.assertEqual(rejected(report), [(2, "duplicate-seq"), (2, "duplicate-seq")])
        self.assertIn("the same event again", report["rejected"][0]["detail"])
        self.assertIn("a different event", report["rejected"][1]["detail"])
        self.assertEqual(state(report), state(resume.decide(first)))

    def test_a_reused_event_id_is_rejected(self):
        first = chain()[:2]
        report = resume.decide(first + [merged(3, 2, "m1", "api", 1, "a1")])
        self.assertEqual(rejected(report), [(3, "duplicate-id")])
        self.assertIn("already accepted at seq 2", report["rejected"][0]["detail"])
        # An event that repeats both is a repeated number first: that is the stronger statement.
        both = resume.decide(first + [merged(2, 2, "m1", "api", 1, "a1")])
        self.assertEqual(rejected(both), [(2, "duplicate-seq")])
        self.assertEqual(state(report), state(resume.decide(first)))

    def test_a_rollback_takes_the_pending_acceptance_back_and_keeps_the_audit(self):
        events = chain() + [rolled_back(4, 3, "r1", "api", "a1"), deployed(5, 4, "d2", "api", "a1")]
        accept_key = "accept:T-one:da8bc6a1acce"
        undone = resume.decide(events[:4])
        self.assertEqual(keys(undone), ["deploy:staging:api@a1", accept_key, "deploy:staging:api@a1#2"])
        self.assertEqual(statuses(undone), ["satisfied", "revoked", "open"])
        self.assertEqual(undone["open"], ["deploy:staging:api@a1#2"])
        self.assertEqual(
            undone["revoked"],
            [{"key": accept_key, "task": "T-one", "reason": "rollback", "by": "r1", "seq": 4,
              "at": clock(3)}],
        )
        task = task_of(undone, "T-one")
        self.assertEqual((task["phase"], task["pending_accept"]), ("waiting-deploys", None))
        self.assertEqual(
            undone["audit"][3]["effects"],
            [{"effect": "rolled-back", "env": "staging", "repo": "api", "sha": "a1", "of": "d1"},
             {"effect": "revoked", "key": accept_key, "reason": "rollback"},
             {"effect": "emitted", "key": "deploy:staging:api@a1#2", "kind": "deploy"}],
        )
        full = resume.decide(events)
        self.assertEqual(keys(full), [
            "deploy:staging:api@a1", accept_key, "deploy:staging:api@a1#2", accept_key + "#2",
        ])
        self.assertEqual(statuses(full), ["satisfied", "revoked", "satisfied", "pending"])
        self.assertEqual(full["open"], [accept_key + "#2"])
        self.assertEqual(len(full["audit"]), 5)
        self.assertEqual(action(full, accept_key)["closed_by"], "r1")
        self.assertEqual(action(full, accept_key)["reason"], "rollback")

    def test_a_revert_returns_the_task_to_waiting_for_its_merge(self):
        events = [
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            merged(3, 2, "m2", "web", 2, "b2"),
            deployed(4, 3, "d1", "api", "a1"),
            deployed(5, 4, "d2", "web", "b2"),
            reverted(6, 5, "v1", "api", 1, "a1"),
            merged(7, 6, "m1b", "api", 1, "a1b"),
            deployed(8, 7, "d3", "api", "a1b"),
        ]
        undone = resume.decide(events[:6])
        self.assertEqual(statuses(undone), ["satisfied", "satisfied", "revoked"])
        self.assertEqual(undone["open"], [])
        self.assertEqual(undone["revoked"][0]["reason"], "revert")
        task = task_of(undone, "T-two")
        self.assertEqual(task["phase"], "waiting-merges")
        self.assertEqual(
            task["waiting_for"],
            [{"what": "merge", "ref": "api#1", "repo": "api", "pr": 1, "running": "a1"}],
        )
        full = resume.decide(events)
        self.assertEqual(keys(full)[3:], ["deploy:staging:api@a1b", "accept:T-two:5cdf3d24da75"])
        self.assertEqual(statuses(full)[3:], ["satisfied", "pending"])
        # A check that was still open when the merge was reverted is superseded, and the same
        # check needed again later is asked again — under its next attempt.
        again = resume.decide([
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            merged(3, 2, "m2", "web", 2, "b2"),
            reverted(4, 3, "v1", "api", 1, "a1"),
            merged(5, 4, "m1b", "api", 1, "a1b"),
        ])
        self.assertEqual(keys(again), [
            "deploy:staging:api@a1", "deploy:staging:web@b2",
            "deploy:staging:api@a1b", "deploy:staging:web@b2#2",
        ])
        self.assertEqual(statuses(again), ["superseded", "superseded", "open", "open"])

    def test_a_later_deployment_moves_the_environment_and_the_acceptance_is_taken_back(self):
        events = chain() + [
            deployed(4, 3, "d2", "api", "a2"),
            deployed(5, 4, "d3", "api", "a3"),
            deployed(6, 5, "d4", "api", "a1"),
        ]
        moved = resume.decide(events[:4])
        self.assertEqual(keys(moved), [
            "deploy:staging:api@a1", "accept:T-one:da8bc6a1acce", "deploy:staging:api@a1#2",
        ])
        self.assertEqual(statuses(moved), ["satisfied", "revoked", "open"])
        self.assertEqual(moved["revoked"][0]["reason"], "drift")
        self.assertEqual(moved["open"], ["deploy:staging:api@a1#2"])
        task = task_of(moved, "T-one")
        self.assertEqual(task["phase"], "waiting-deploys")
        self.assertEqual(task["waiting_for"][0]["running"], "a2")
        # A second move, still away from the required revision, asks nothing new.
        twice = resume.decide(events[:5])
        self.assertEqual(keys(twice), keys(moved))
        full = resume.decide(events)
        self.assertEqual(keys(full), [
            "deploy:staging:api@a1", "accept:T-one:da8bc6a1acce",
            "deploy:staging:api@a1#2", "accept:T-one:da8bc6a1acce#2",
        ])
        self.assertEqual(statuses(full), ["satisfied", "revoked", "satisfied", "pending"])

    def test_a_rollback_or_revert_of_something_unseen_or_superseded_is_refused(self):
        base = [
            bind(1, 0, "t1", "T-one", ["api#1"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            deployed(3, 2, "d1", "api", "a1"),
            deployed(4, 3, "d2", "api", "a2"),
            rolled_back(5, 4, "r1", "api", "a2"),
            merged(6, 5, "m2", "api", 2, "a9"),
        ]
        cases = [
            ("a revision that was never deployed", [rolled_back(7, 6, "x", "api", "never")], "missing-reference"),
            ("a deployment already rolled back", [rolled_back(7, 6, "x", "api", "a2")], "conflict"),
            ("a deployment a later one superseded", [rolled_back(7, 6, "x", "api", "a1")], "conflict"),
            ("a pull request that was never merged", [reverted(7, 6, "x", "api", 3, "a3")], "missing-reference"),
            ("a revision of a merged pull request that was not merged",
             [reverted(7, 6, "x", "api", 2, "a8")], "missing-reference"),
            ("a merge already reverted",
             [reverted(7, 6, "x", "api", 1, "a1"), reverted(8, 7, "y", "api", 1, "a1")], "conflict"),
            ("an old revision after the pull request was merged again",
             [reverted(7, 6, "x", "api", 1, "a1"), merged(8, 7, "m1b", "api", 1, "a1b"),
              reverted(9, 8, "y", "api", 1, "a1")], "conflict"),
            ("a pull request merged at another revision now",
             [reverted(7, 6, "x", "api", 2, "a9"), merged(8, 7, "m2b", "api", 2, "a9b"),
              reverted(9, 8, "y", "api", 2, "a9")], "conflict"),
        ]
        for what, extra, reason in cases:
            with self.subTest(what):
                report = resume.decide(base + extra)
                self.assertEqual(rejected(report), [(extra[-1]["seq"], reason)])
                self.assertEqual(state(report), state(resume.decide(base + extra[:-1])))
        # The same undo of a merge the stream does carry is a fact, and un-readies the task.
        real = resume.decide(base + [reverted(7, 6, "x", "api", 1, "a1")])
        self.assertEqual(real["rejected"], [])
        self.assertEqual(task_of(real, "T-one")["phase"], "waiting-merges")
        self.assertEqual(real["open"], [])

    def test_a_missing_merge_never_dispatches_acceptance(self):
        events = [
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            deployed(3, 2, "d1", "web", "b2"),
            merged(4, 3, "m2", "web", 2, "b2"),
            deployed(5, 4, "d2", "api", "a1"),
        ]
        without = resume.decide(events[:3])
        self.assertEqual(without["actions"], [])
        self.assertEqual(without["rejected"], [])
        self.assertEqual(
            task_of(without, "T-two")["waiting_for"],
            [{"what": "merge", "ref": "web#2", "repo": "web", "pr": 2, "running": "b2"}],
        )
        full = resume.decide(events)
        self.assertEqual(keys(full), ["deploy:staging:api@a1", "accept:T-two:1a88dc08e00e"])

    def test_a_required_pull_request_that_never_merges_leaves_the_task_waiting(self):
        report = resume.decide([
            bind(1, 0, "t1", "T-one", ["api#1"]),
            deployed(2, 1, "d1", "api", "a1"),
        ])
        self.assertEqual(report["actions"], [])
        self.assertEqual(report["open"], [])
        task = task_of(report, "T-one")
        self.assertEqual((task["phase"], task["pending_accept"]), ("waiting-merges", None))
        self.assertEqual(task["waiting_for"][0]["running"], "a1")

    def test_action_keys_are_the_same_for_the_same_events_and_for_independent_orders(self):
        events = [
            bind(1, 0, "t1", "T-two", ["api#1", "web#2"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            merged(3, 2, "m2", "web", 2, "b2"),
            deployed(4, 3, "d1", "api", "a1"),
            deployed(5, 4, "d2", "web", "b2"),
        ]
        self.assertEqual(resume.dump(resume.decide(events)), resume.dump(resume.decide(list(events))))
        swapped = events[:3] + [deployed(4, 3, "d2", "web", "b2"), deployed(5, 4, "d1", "api", "a1")]
        self.assertEqual(set(keys(resume.decide(swapped))), set(keys(resume.decide(events))))
        self.assertEqual(resume.decide(swapped)["open"], resume.decide(events)["open"])
        with_stranger = events[:2] + [merged(3, 2, "m9", "other", 9, "z9")] + [
            merged(4, 3, "m2", "web", 2, "b2"),
            deployed(5, 4, "d1", "api", "a1"),
            deployed(6, 5, "d2", "web", "b2"),
        ]
        self.assertEqual(resume.decide(with_stranger)["open"], resume.decide(events)["open"])
        # The revision digest is the documented formula and does not depend on the order given.
        self.assertEqual(resume.revision_digest({"api": "a1", "web": "b2"}), "1a88dc08e00e")
        self.assertEqual(resume.revision_digest({"web": "b2", "api": "a1"}), "1a88dc08e00e")
        self.assertEqual(resume.revision_digest({"api": "a1"}), "da8bc6a1acce")
        self.assertEqual(resume.revision_digest({"api": "a2", "web": "b2"}), "619a33400e97")
        self.assertEqual(resume.key_for("deploy:prod:api@a1", 1), "deploy:prod:api@a1")
        self.assertEqual(resume.key_for("deploy:prod:api@a1", 2), "deploy:prod:api@a1#2")
        self.assertEqual(resume.key_for("deploy:prod:api@a1", 3), "deploy:prod:api@a1#3")

    def test_a_key_is_emitted_once_and_a_reissue_carries_the_next_attempt(self):
        events = chain() + [
            rolled_back(4, 3, "r1", "api", "a1"),
            deployed(5, 4, "d2", "api", "a1"),
            rolled_back(6, 5, "r2", "api", "a1"),
            deployed(7, 6, "d3", "api", "a1"),
        ]
        report = resume.decide(events)
        self.assertEqual(keys(report), [
            "deploy:staging:api@a1", "accept:T-one:da8bc6a1acce",
            "deploy:staging:api@a1#2", "accept:T-one:da8bc6a1acce#2",
            "deploy:staging:api@a1#3", "accept:T-one:da8bc6a1acce#3",
        ])
        self.assertEqual(statuses(report), ["satisfied", "revoked", "satisfied", "revoked",
                                           "satisfied", "pending"])
        self.assertEqual([item["attempt"] for item in report["actions"]], [1, 1, 2, 2, 3, 3])
        self.assertEqual(len(set(keys(report))), len(keys(report)))

    def test_malformed_events_are_rejected_with_a_reason_and_change_nothing(self):
        base = chain()[:2]
        before = state(resume.decide(base))
        merge_fields = {"repo": "api", "pr": 2, "sha": "a2"}
        task_fields = {"task": "T-two", "owner": "lin", "env": "staging", "requires": ["api#2"]}
        deploy_fields = {"env": "staging", "repo": "api", "sha": "a2"}
        cases = [
            ["not", "an", "object"], "an event", 7, None,
            {"at": clock(2), "id": "x", "kind": "merge", **merge_fields},
            {"seq": "3", "at": clock(2), "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3.0, "at": clock(2), "id": "x", "kind": "merge", **merge_fields},
            {"seq": True, "at": clock(2), "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": clock(2), "kind": "merge", **merge_fields},
            {"seq": 3, "at": clock(2), "id": "", "kind": "merge", **merge_fields},
            {"seq": 3, "at": clock(2), "id": " x", "kind": "merge", **merge_fields},
            {"seq": 3, "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": "2026-04-01", "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": "2026-04-01T09:02:00", "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": "2026-04-01 09:02:00Z", "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": "2026-13-01T09:02:00Z", "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": "2026-04-01T09:02:00.123456789Z", "id": "x", "kind": "merge", **merge_fields},
            {"seq": 3, "at": clock(2), "id": "x", **merge_fields},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merged", **merge_fields},
            {"seq": 3, "at": clock(2), "id": "x", "kind": 5, **merge_fields},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", "origin": "real-ish", **merge_fields},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=[])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires="api#2")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["api#0"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["api#x"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["api#-2"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["#2"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["api#2#3"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["a b#2"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=[2])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, requires=["api#2", "api#2"])},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, owner="")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, owner=5)},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, env="pro d")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, env="prod:1")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, task="")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, task="T two")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "task", **dict(task_fields, task="T:two")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, pr=0)},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, pr="2")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, pr=True)},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, pr=2.0)},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, sha="")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, sha="a b")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, sha="a@b")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, repo="a:b")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "merge", **dict(merge_fields, repo="")},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "deploy", "repo": "api", "sha": "a2"},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "deploy", "env": "staging", "sha": "a2"},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "deploy", **dict(deploy_fields, sha=None)},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "revert", "repo": "api", "pr": 2},
            {"seq": 3, "at": clock(2), "id": "x", "kind": "rollback", "repo": "api", "sha": "a2"},
        ]
        for bad in cases:
            with self.subTest(bad=bad):
                report = resume.decide(base + [bad])
                number = bad.get("seq") if isinstance(bad, dict) else None
                if isinstance(number, bool) or not isinstance(number, int):
                    number = None
                self.assertEqual(rejected(report), [(number, "malformed")])
                self.assertTrue(report["rejected"][0]["detail"])
                self.assertEqual(state(report), before)
        self.assertEqual(resume.decide(base + cases[:1] + cases[1:2])["counts"]["rejected"], 2)
        # A timestamp with an offset or a fraction is read, and written back as UTC.
        offset = resume.decide(base + [dict(deployed(3, 2, "d1", "api", "a1"), at="2026-04-01T11:02:00+02:00")])
        self.assertEqual(offset["rejected"], [])
        self.assertEqual(offset["audit"][2]["at"], "2026-04-01T09:02:00Z")
        fraction = resume.decide(base + [dict(deployed(3, 2, "d1", "api", "a1"), at="2026-04-01T09:02:00.5Z")])
        self.assertEqual(fraction["rejected"], [])
        self.assertEqual(fraction["audit"][2]["at"], "2026-04-01T09:02:00.5Z")
        self.assertEqual(fraction["open"], ["accept:T-one:da8bc6a1acce"])

    def test_a_gap_in_the_sequence_is_reported_not_rejected(self):
        report = resume.decide([
            bind(1, 0, "t1", "T-one", ["api#1"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            deployed(5, 2, "d1", "api", "a1"),
        ])
        self.assertEqual(report["rejected"], [])
        self.assertEqual(report["gaps"], [{"after": 2, "before": 5}])
        # A number that arrived and was refused is seen: it is not a gap.
        seen = resume.decide([
            bind(1, 0, "t1", "T-one", ["api#1"]),
            merged(2, 1, "m1", "api", 1, "a1"),
            {"seq": 3, "at": clock(2), "id": "x", "kind": "nope"},
            deployed(4, 2, "d1", "api", "a1"),
        ])
        self.assertEqual(rejected(seen), [(3, "malformed")])
        self.assertEqual(seen["gaps"], [])
        # Numbers that do not start at 1 are nobody's gap.
        self.assertEqual(resume.decide([bind(10, 0, "t1", "T-one", ["api#1"]),
                                       merged(11, 1, "m1", "api", 1, "a1")])["gaps"], [])


class Tooling(unittest.TestCase):
    def test_the_clock_is_fixed_and_no_wall_clock_is_read(self):
        with open(os.path.join(ROOT, "resume.py"), "r", encoding="utf-8") as handle:
            tree = ast.parse(handle.read())
        imported = set()
        called = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imported.update(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                imported.add(node.module)
            elif isinstance(node, ast.Call):
                if isinstance(node.func, ast.Attribute):
                    called.add(node.func.attr)
                elif isinstance(node.func, ast.Name):
                    called.add(node.func.id)
        self.assertEqual(imported, {"__future__", "argparse", "hashlib", "json", "re", "sys", "datetime"})
        for name in ("now", "utcnow", "today", "time", "monotonic", "random", "uuid4", "uuid1"):
            self.assertNotIn(name, called, "resume.py reads %s()" % name)

        events = chain() + [merged(4, 3, "m9", "web", 9, "z9")]
        default = resume.decide(events)
        fixed = resume.decide(events, now="2026-04-01T10:00:00Z")
        self.assertEqual(default["as_of"], clock(3))
        self.assertEqual(fixed["as_of"], "2026-04-01T10:00:00Z")
        self.assertEqual(action(fixed, "accept:T-one:da8bc6a1acce")["open_for"], 58 * 60)
        self.assertEqual(action(default, "accept:T-one:da8bc6a1acce")["open_for"], 60)
        for report in (default, fixed):
            report.pop("as_of")
            for item in report["actions"]:
                item.pop("open_for", None)
        self.assertEqual(default, fixed)
        self.assertEqual(resume.dump(resume.decide(events)), resume.dump(resume.decide(events)))
        # A clock that is not a timestamp is refused, not guessed at.
        with self.assertRaises(resume.Rejected):
            resume.decide(events, now="tomorrow")
        early = resume.decide(events, now="2026-04-01T09:00:30Z")
        self.assertEqual(action(early, "accept:T-one:da8bc6a1acce")["open_for"], 0)

    def test_the_fold_reads_nothing_and_starts_nothing(self):
        opened = []
        real_open = builtins.open

        def guarded(file, mode="r", *args, **kwargs):
            opened.append((file, mode))
            if any(flag in mode for flag in "wax+"):
                raise AssertionError("the fold opened %r for writing" % (file,))
            return real_open(file, mode, *args, **kwargs)

        def no_os_open(*args, **kwargs):
            raise AssertionError("the fold called os.open")

        streams = [replay.load_fixture(path)["events"] for path in replay.fixture_paths()]
        with mock.patch.object(builtins, "open", guarded), mock.patch.object(os, "open", no_os_open):
            for events in streams:
                resume.decide(events)
        self.assertEqual(opened, [])

    def test_the_cli_replays_a_file_and_reads_standard_input_and_writes_nothing(self):
        events = chain()
        script = os.path.join(ROOT, "resume.py")
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "events.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(events, handle)
            lines = os.path.join(tmp, "events.jsonl")
            with open(lines, "w", encoding="utf-8") as handle:
                handle.write("\n".join(json.dumps(event) for event in events) + "\n")
            home = os.path.join(tmp, "home")
            os.makedirs(home)
            with open(os.path.join(home, "task.json"), "w", encoding="utf-8") as handle:
                handle.write('{"id": "T-one"}')
            shim = os.path.join(tmp, "bin")
            os.makedirs(shim)
            marker = os.path.join(tmp, "harness-was-called")
            harness = os.path.join(shim, "harness")
            with open(harness, "w", encoding="utf-8") as handle:
                handle.write('#!/bin/sh\ntouch "%s"\n' % marker)
            os.chmod(harness, 0o755)
            env = dict(os.environ, PATH=shim + os.pathsep + os.environ.get("PATH", ""),
                       HARNESS_HOME=home, PYTHONDONTWRITEBYTECODE="1")
            env.pop("PYTHONPATH", None)

            def tree():
                found = {}
                for base, _dirs, files in os.walk(tmp):
                    for name in files:
                        full = os.path.join(base, name)
                        with open(full, "rb") as handle:
                            found[os.path.relpath(full, tmp)] = hashlib.sha256(handle.read()).hexdigest()
                return found

            def run(args, stdin=None):
                return subprocess.run([sys.executable, "-B", script] + args, cwd=tmp, env=env,
                                      input=stdin, capture_output=True, text=True)

            before = tree()
            out = run(["replay", path])
            self.assertEqual(out.returncode, 0, out.stderr)
            self.assertEqual(json.loads(out.stdout), resume.decide(events))
            piped = run(["replay"], stdin=json.dumps(events))
            self.assertEqual(piped.returncode, 0, piped.stderr)
            self.assertEqual(json.loads(piped.stdout), resume.decide(events))
            for source in (lines, os.path.join(ROOT, "fixtures", "synthetic-two-repo.json")):
                self.assertEqual(run(["replay", source]).returncode, 0)
            self.assertEqual(json.loads(run(["replay", lines]).stdout), resume.decide(events))
            page = run(["replay", path, "--text"])
            self.assertEqual(page.returncode, 0, page.stderr)
            self.assertIn("accept:T-one:da8bc6a1acce", page.stdout)
            self.assertIn("pending for", page.stdout)
            self.assertEqual(run(["replay", path, "--now", "2026-04-01T10:00:00Z"]).returncode, 0)
            self.assertEqual(tree(), before)
            self.assertFalse(os.path.exists(marker), "the replay called harness")

            missing = run(["replay", os.path.join(tmp, "nope.json")])
            self.assertEqual(missing.returncode, 2)
            self.assertTrue(missing.stderr.startswith("error: "), missing.stderr)
            broken = os.path.join(tmp, "broken.json")
            with open(broken, "w", encoding="utf-8") as handle:
                handle.write("{not json")
            before_errors = tree()
            self.assertEqual(run(["replay", broken]).returncode, 2)
            self.assertEqual(run(["replay", path, "--now", "tomorrow"]).returncode, 2)
            self.assertEqual(run([]).returncode, 0)
            self.assertIn("replay", run([]).stdout)
            self.assertEqual(tree(), before_errors)

    def test_the_report_has_its_schema_and_its_fields(self):
        report = resume.decide(chain() + [
            deployed(4, 3, "d2", "api", "a2"),
            rolled_back(5, 4, "r1", "api", "a2"),
            {"seq": 6, "at": clock(5), "id": "x", "kind": "nope"},
            merged(7, 5, "m2", "api", 2, "a9"),
        ])
        self.assertEqual(report["schema"], "harness.rec01.report/v1")
        self.assertEqual(set(report), {
            "schema", "as_of", "counts", "origins", "gaps", "actions", "open", "rejected",
            "revoked", "tasks", "audit",
        })
        for item in report["actions"]:
            self.assertLessEqual(
                {"key", "base", "attempt", "kind", "status", "emitted_seq", "emitted_at", "emitted_by"},
                set(item),
            )
            self.assertIn(item["status"], STATUSES)
            if item["kind"] == "deploy":
                self.assertLessEqual({"env", "repo", "sha", "tasks", "why"}, set(item))
                self.assertEqual(item["key"].split("#")[0], "deploy:%s:%s@%s" % (item["env"], item["repo"], item["sha"]))
            else:
                self.assertLessEqual({"task", "owner", "env", "rev", "revisions", "requires", "why"}, set(item))
                self.assertEqual(item["key"].split("#")[0], "accept:%s:%s" % (item["task"], item["rev"]))
            if item["status"] in ("open", "pending"):
                self.assertIn("open_for", item)
            else:
                self.assertLessEqual({"closed_seq", "closed_at", "closed_by"}, set(item))
                self.assertNotIn("open_for", item)
        self.assertEqual(report["open"], [item["key"] for item in report["actions"]
                                         if item["status"] in ("open", "pending")])
        self.assertEqual(report["counts"]["events"], len(report["audit"]))
        self.assertEqual(report["counts"]["accepted"] + report["counts"]["rejected"], len(report["audit"]))
        self.assertEqual(sum(report["origins"].values()), report["counts"]["accepted"])
        self.assertEqual([entry["seq"] for entry in report["audit"]], [1, 2, 3, 4, 5, 6, 7])
        for entry in report["audit"]:
            self.assertIn(entry["outcome"], ("accepted", "rejected"))
            if entry["outcome"] == "accepted":
                self.assertIsInstance(entry["effects"], list)
            else:
                self.assertIn(entry["reason"], REASONS)
                self.assertTrue(entry["detail"])
        self.assertEqual(len(report["audit"]), 7, "the audit keeps every event, whatever became of it")


class Fixtures(unittest.TestCase):
    def test_every_fixture_matches_its_expectation(self):
        reports = reports_of()
        self.assertEqual(sorted(reports), FIXTURE_NAMES)
        for run in all_runs():
            self.assertEqual(run["problems"], [], "%s: %s" % (run["name"], run["problems"]))
            found = keys(run["report"])
            self.assertEqual(len(found), len(set(found)), "%s repeats a key" % run["name"])
            self.assertTrue(run["report"]["audit"])

    def test_the_counterexamples_hold_what_they_are_counterexamples_of(self):
        reports = reports_of()
        reasons = {
            name: {item["reason"] for item in reports[name]["rejected"]}
            for name in ("counter-out-of-order", "counter-duplicate", "counter-missing-event")
        }
        self.assertEqual(reasons["counter-out-of-order"], {"seq-regression", "time-regression"})
        self.assertEqual(reasons["counter-duplicate"], {"duplicate-seq", "duplicate-id"})
        self.assertEqual(reasons["counter-missing-event"], {"missing-reference"})
        undone = {
            name: {item["reason"] for item in reports[name]["revoked"]}
            for name in ("counter-rollback", "counter-drift")
        }
        self.assertEqual(undone["counter-rollback"], {"rollback", "revert"})
        self.assertEqual(undone["counter-drift"], {"drift"})
        # An order violation never reaches the decisions: nothing was dispatched by it.
        late = reports["counter-out-of-order"]
        self.assertEqual([item["emitted_by"] for item in late["actions"]], ["m-web17", "d-web17"])
        # A restated fact dispatches nothing a second time.
        again = reports["counter-duplicate"]
        self.assertEqual(len(again["actions"]), 2)
        self.assertEqual([entry["effects"][0]["effect"] for entry in again["audit"]
                          if entry["outcome"] == "accepted" and entry["seq"] in (3, 6)], ["unchanged", "unchanged"])

    def test_every_rejection_names_its_reason_and_its_words(self):
        seen = set()
        for run in all_runs():
            for item in run["report"]["rejected"]:
                self.assertIn(item["reason"], REASONS)
                self.assertIsInstance(item["detail"], str)
                self.assertTrue(item["detail"].strip())
                seen.add(item["reason"])
        self.assertEqual(seen, {"seq-regression", "time-regression", "duplicate-seq", "duplicate-id",
                                "missing-reference", "conflict"})

    def test_the_real_samples_hold_no_identifier_and_label_every_event(self):
        reports = reports_of()
        for name in ("real-two-repo", "real-two-repo-as-recorded"):
            fixture = replay.load_fixture(os.path.join(replay.FIXTURES, name + ".json"))
            report = reports[name]
            events = fixture["events"]
            origins = [event["origin"] for event in events]
            self.assertEqual(fixture["provenance"]["kind"], "real")
            self.assertLessEqual(set(origins), {"real", "annotated"})
            self.assertEqual(origins.count("real"), fixture["provenance"]["real_events"])
            self.assertEqual(origins.count("annotated"), fixture["provenance"]["annotated_events"])
            self.assertEqual(report["origins"], {"real": 36, "annotated": origins.count("annotated")})
            self.assertEqual(report["rejected"], [])
            self.assertEqual([event["seq"] for event in events], list(range(1, len(events) + 1)))
            self.assertEqual([event["at"] for event in events], sorted(event["at"] for event in events))
            real = [event for event in events if event["origin"] == "real"]
            self.assertEqual({event["kind"] for event in real}, {"merge"})
            self.assertEqual({event["repo"] for event in real}, {"svc-a", "svc-b"})
            for event in real:
                self.assertRegex(event["id"], r"^m-svc-[ab]-[1-9][0-9]*$")
                self.assertRegex(event["sha"], r"^[0-9a-f]{40}$")
                self.assertRegex(event["at"], r"^2026-01-05T")
            # The real shape: numbers do not follow time, and merges come in bursts and in pauses.
            per_repo = {}
            for event in real:
                per_repo.setdefault(event["repo"], []).append(event["pr"])
            self.assertTrue(any(numbers != sorted(numbers) for numbers in per_repo.values()))
            moments = [resume.parse_moment(event["at"]) for event in real]
            pauses = [(later - earlier).total_seconds() for earlier, later in zip(moments, moments[1:])]
            self.assertLess(min(pauses), 20)
            self.assertGreater(max(pauses), 3600)
            # The binding is annotated; nothing in the file points at a source.
            bound = [event for event in events if event["kind"] == "task"]
            self.assertEqual([event["origin"] for event in bound], ["annotated"])
            text = json.dumps(fixture, ensure_ascii=False)
            for pattern in (r"https?://", r"[\w.+-]+@[\w-]+\.[\w.]+", r"/(?:Users|home)/", r"github", r"\bgh\b"):
                self.assertNotRegex(text, pattern)
        annotated = reports["real-two-repo"]
        self.assertEqual([item["kind"] for item in annotated["actions"]], ["deploy", "accept"])
        self.assertEqual(len(annotated["open"]), 1)
        recorded = reports["real-two-repo-as-recorded"]
        self.assertEqual([item["kind"] for item in recorded["actions"]], ["deploy", "deploy"])
        self.assertEqual(statuses(recorded), ["open", "open"])
        self.assertEqual(task_of(recorded, "T-quote-lock")["phase"], "waiting-deploys")

    def test_desensitize_keeps_intervals_and_gaps_and_drops_every_identifier(self):
        raw = {
            "name": "sample",
            "shift_to": "2026-01-05T04:00:00Z",
            "repos": {
                "alpha-repo": {"alias": "svc-a", "pr_offset": -100},
                "beta.repo": {"alias": "svc-b", "pr_offset": -200},
            },
            "merges": [
                {"repo": "alpha-repo", "pr": 101, "sha": "1" * 40, "at": "2026-05-01T10:00:00Z"},
                {"repo": "beta.repo", "pr": 205, "sha": "2" * 40, "at": "2026-05-01T10:00:13Z"},
                {"repo": "alpha-repo", "pr": 103, "sha": "3" * 40, "at": "2026-05-01T11:30:00Z"},
            ],
            "annotations": [
                {"id": "t1", "kind": "task", "at": "2026-05-01T09:00:00Z", "task": "T-x", "owner": "lin",
                 "env": "prod", "requires": ["alpha-repo#101", "beta.repo#205"]},
                {"id": "d1", "kind": "deploy", "at": "2026-05-01T12:00:00Z", "env": "prod",
                 "repo": "alpha-repo", "sha_of": "alpha-repo#101"},
                {"id": "d2", "kind": "deploy", "at": "2026-05-01T12:05:00Z", "env": "prod",
                 "repo": "beta.repo", "sha_of": "beta.repo#205"},
            ],
            "provenance": "a made-up raw record",
            "expect": {
                "counts": {"accepted": 6, "rejected": 0},
                "actions": [
                    {"key": "deploy:prod:svc-a@{sha:alpha-repo#101}", "kind": "deploy", "status": "satisfied"},
                    {"key": "deploy:prod:svc-b@{sha:beta.repo#205}", "kind": "deploy", "status": "satisfied"},
                    {"key": "accept:T-x:{rev:alpha-repo#101+beta.repo#205}", "kind": "accept",
                     "status": "pending"},
                ],
                "open": ["accept:T-x:{rev:alpha-repo#101+beta.repo#205}"],
                "rejected": [],
                "revoked": [],
                "tasks": {"T-x": {"phase": "awaiting-acceptance",
                                  "pending_accept": "accept:T-x:{rev:alpha-repo#101+beta.repo#205}"}},
            },
        }
        fixture = desensitize.desensitize(raw)
        text = json.dumps(fixture, ensure_ascii=False)
        for identifier in ("alpha-repo", "beta.repo", "2026-05-01", "1111111111", "2222222222", "3333333333"):
            self.assertNotIn(identifier, text)
        events = fixture["events"]
        self.assertEqual([event["seq"] for event in events], [1, 2, 3, 4, 5, 6])
        self.assertEqual(events[0]["at"], "2026-01-05T04:00:00Z")
        raw_times = sorted(resume.parse_moment(item["at"]) for item in raw["merges"] + raw["annotations"])
        new_times = [resume.parse_moment(event["at"]) for event in events]
        self.assertEqual(
            [(later - earlier).total_seconds() for earlier, later in zip(new_times, new_times[1:])],
            [(later - earlier).total_seconds() for earlier, later in zip(raw_times, raw_times[1:])],
        )
        merges = [event for event in events if event["kind"] == "merge"]
        self.assertEqual([event["pr"] for event in merges], [1, 5, 3])  # 101, 205, 103 less the offsets
        self.assertEqual([event["repo"] for event in merges], ["svc-a", "svc-b", "svc-a"])
        self.assertEqual([event["origin"] for event in events],
                         ["annotated", "real", "real", "real", "annotated", "annotated"])
        self.assertEqual(merges[0]["sha"], hashlib.sha256(b"rec01/" + b"1" * 40).hexdigest()[:40])
        self.assertEqual(fixture["provenance"], {
            "kind": "real", "note": "a made-up raw record", "real_events": 3, "annotated_events": 3,
        })
        for placeholder in ("{sha:", "{rev:", "{ref:"):
            self.assertNotIn(placeholder, json.dumps(fixture["expect"]))
        self.assertEqual(replay.check(fixture, resume.decide(events)), [])
        self.assertEqual(
            action(resume.decide(events), fixture["expect"]["open"][0])["revisions"],
            {merges[0]["repo"]: merges[0]["sha"], merges[1]["repo"]: merges[1]["sha"]},
        )
        # A number that the offset would take to zero or below is refused, not written.
        with self.assertRaises(ValueError):
            desensitize.desensitize(dict(raw, repos={"alpha-repo": {"alias": "svc-a", "pr_offset": -101},
                                                     "beta.repo": {"alias": "svc-b", "pr_offset": -200}}))

    def test_the_recorded_replay_is_what_the_fixtures_give(self):
        with open(replay.RESULTS, "r", encoding="utf-8") as handle:
            recorded = handle.read()
        self.assertEqual(recorded, resume.dump(replay.results_of(all_runs())) + "\n")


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
    print("rec01 tests: %d/%d passed%s" % (ran - failed, ran,
                                           (" (%d skipped)" % skipped) if skipped else ""))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
