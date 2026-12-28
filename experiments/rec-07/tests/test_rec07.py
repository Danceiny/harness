#!/usr/bin/env python3
"""Tests for REC-07 (#427): the frozen protocol, the carriers, the judge, the real history and
the boundaries.

Run: python3 experiments/rec-07/tests/test_rec07.py
Prints `ok - <name>` lines and a final `rec07 tests: N/N passed` summary.
Standard library only; no wall clock, no network, no model calls, never the real home.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time
import unittest
from itertools import groupby
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT))

import claim_lease as cl  # noqa: E402
import history_adapter as ha  # noqa: E402
import replay  # noqa: E402
import synthetic  # noqa: E402
from synthetic import A, A1, A2, B, B1, C, C1, at, claim, handoff, note, pr, renew  # noqa: E402

PROTOCOL = replay.load_protocol()
ANNOTATIONS = ha.load_annotations()
RESULTS = ROOT / "results"
RAW_DISPATCH = re.compile(r"\b(?:ctx|task)_[0-9a-f]{12}\b")


def state_of(events, now, work_item=synthetic.WORK_ITEM):
    return cl.judge(events, now, replay.policy())["items"][work_item]


class ProtocolTests(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        recorded = json.loads((RESULTS / "decision.json").read_text(encoding="utf-8"))
        self.assertEqual(replay.sha256_file(str(ROOT / "protocol.json")), recorded["protocol_sha256"])

    def test_the_judge_uses_the_policy_the_protocol_states(self):
        self.assertEqual(cl.Policy().as_dict(), PROTOCOL["policy"])
        self.assertEqual(sorted(PROTOCOL["policy"]), sorted(cl.DEFAULT_POLICY))

    def test_the_protocol_names_every_state_kind_and_boundary(self):
        self.assertEqual(sorted(PROTOCOL["states"]), sorted(cl.STATES))
        self.assertEqual(sorted(PROTOCOL["event_stream"]["carriers"]), sorted(cl.SOURCES))
        for kind in cl.KINDS:
            self.assertIn(kind, PROTOCOL["event_stream"]["fields"])
        self.assertGreaterEqual(len(PROTOCOL["integration_boundaries"]), 6)
        self.assertGreaterEqual(len(PROTOCOL["not_guaranteed"]), 3)

    def test_every_state_has_guidance(self):
        for state in cl.STATES:
            self.assertTrue(cl.GUIDANCE[state].strip())

    def test_durations_and_times_parse_and_nothing_else_does(self):
        self.assertEqual(cl.parse_duration("1h30m").total_seconds(), 5400)
        self.assertEqual(cl.parse_duration("7d").total_seconds(), 604800)
        for bad in ("", "2", "2h30", "-1h", "1.5h", "abc", 2):
            with self.assertRaises(ValueError, msg=repr(bad)):
                cl.parse_duration(bad)
        self.assertEqual(cl.fmt_time(cl.parse_time("2026-12-26T15:50:22Z")), "2026-12-26T15:50:22Z")
        self.assertEqual(cl.fmt_time(cl.parse_time("2026-12-26T19:50:22+04:00")), "2026-12-26T15:50:22Z")
        for bad in ("", "2026-12-26", "2026-12-26T15:50:22", "yesterday", None, 7):
            with self.assertRaises(ValueError, msg=repr(bad)):
                cl.parse_time(bad)

    def test_a_pid_a_path_and_an_account_are_not_identities(self):
        self.assertIsNone(cl.identity_problem("exec-7"))
        self.assertIsNone(cl.identity_problem("run.2026-12-26T15:50:22Z"))
        for value, problem in (("48213", "pid_like"), ("/home/agent/run", "path_like"),
                               ("~/run", "path_like"), ("./run", "path_like"),
                               ("bot@example.com", "account_like"), ("anonymous", "anonymous"),
                               ("Anon", "anonymous"), ("", "missing"), (None, "missing"),
                               ("two words", "malformed")):
            self.assertEqual(cl.identity_problem(value), problem, value)

    def test_a_generation_is_a_positive_integer(self):
        self.assertTrue(cl.is_generation(1))
        for value in (0, -1, True, False, "1", 1.0, None):
            self.assertFalse(cl.is_generation(value), repr(value))

    def test_the_policy_rejects_an_unknown_key(self):
        with self.assertRaises(ValueError):
            cl.Policy(ttl="1h")


class CarrierTests(unittest.TestCase):
    def test_a_comment_round_trips(self):
        event = claim(1, 0, A, A1, 1, 8)
        text = cl.render_comment(event, "认领 #427")
        records = cl.comment_events(text, synthetic.WORK_ITEM, 1, at(0))
        self.assertEqual(len(records), 2)
        self.assertEqual(records[0]["kind"], "claim")
        self.assertEqual(records[0]["executor"], A)
        self.assertEqual(records[0]["generation"], 1)
        self.assertEqual(records[1]["kind"], "note")
        self.assertEqual(records[1]["text"], "认领 #427")

    def test_plain_text_is_a_note(self):
        records = cl.comment_events("有人在做这个吗？", synthetic.WORK_ITEM, 4, at(0))
        self.assertEqual([r["kind"] for r in records], ["note"])
        self.assertEqual(records[0]["seq"], 4)
        self.assertEqual(records[0]["source"], "issue_comment")

    def test_a_block_for_another_work_item_is_dropped(self):
        text = cl.render_comment(claim(1, 0, A, A1, 1, 8, work_item="rec07#elsewhere"))
        records = cl.comment_events(text, synthetic.WORK_ITEM, 1, at(0))
        self.assertEqual([r["kind"] for r in records], ["note"])

    def test_an_unreadable_block_is_not_a_claim(self):
        text = "```harness.claim-lease\n{not json}\n```\n"
        records = cl.comment_events(text, synthetic.WORK_ITEM, 1, at(0))
        self.assertEqual([r["kind"] for r in records], ["note"])

    def test_the_host_places_every_record(self):
        text = cl.render_comment(claim(1, 0, A, A1, 1, 8)) + cl.render_comment(note(1, 0))
        records = cl.comment_events(text, synthetic.WORK_ITEM, 7, at(3), source="pr_comment",
                                    event_id="gh-comment-1")
        self.assertEqual([r["seq"] for r in records], [7, 8])
        self.assertEqual({r["source"] for r in records}, {"pr_comment"})
        self.assertEqual({r["at"] for r in records}, {at(3)})
        self.assertEqual([r["event_id"] for r in records], ["gh-comment-1#1", "gh-comment-1#2"])

    def test_a_block_without_a_schema_states_no_version(self):
        text = "```harness.claim-lease\n" + json.dumps(
            {"kind": "claim", "executor": A, "run": A1, "generation": 1, "timeout": at(8)}) + "\n```\n"
        records = cl.comment_events(text, synthetic.WORK_ITEM, 1, at(0))
        self.assertNotIn("schema", records[0])
        report = state_of(records, at(1))
        self.assertEqual(report["state"], "incomplete")
        self.assertIn("unsupported_schema", report["holder"]["problems"])

    def test_a_shared_file_and_a_mirror_are_jsonl_of_the_same_records(self):
        events = [claim(1, 0, A, A1, 1, 8), pr(2, 1, 55, "opened", A, A1)]
        path = Path(os.environ.get("TMPDIR", "/tmp")) / ("rec07-jsonl-%d.jsonl" % os.getpid())
        try:
            path.write_text("".join(json.dumps(e, sort_keys=True) + "\n" for e in events),
                            encoding="utf-8")
            records = cl.read_jsonl(str(path))
        finally:
            path.unlink(missing_ok=True)
        self.assertEqual([r["kind"] for r in records], ["claim", "pr"])
        self.assertEqual(state_of(records, at(2))["state"], "valid")

    def test_four_carriers_give_one_answer(self):
        events = [claim(1, 0, A, A1, 1, 8, event_id="e1"), renew(2, 6, A, A1, 1, 20, event_id="e2")]
        canonical = state_of(events, at(7))
        through = state_of(replay.carriers_variant(events), at(7))
        for field in ("state", "holder", "generation", "next_change_at"):
            self.assertEqual(through[field], canonical[field], field)
        self.assertEqual([t["verdict"] for t in through["trace"]],
                         [t["verdict"] for t in canonical["trace"]])
        self.assertEqual(len(through["trace"]), 2)


class JudgeTests(unittest.TestCase):
    def test_every_counterexample_holds(self):
        result = replay.run_scenarios()
        failed = {s["name"]: [c["problems"] for c in s["checks"] if not c["ok"]]
                  for s in result["scenarios"] if not s["ok"]}
        self.assertEqual(failed, {})
        self.assertGreaterEqual(result["total"], 40)

    def test_every_state_is_reached(self):
        cases = {
            "open": ([note(1, 0)], at(1)),
            "valid": ([claim(1, 0, A, A1, 1, 8)], at(1)),
            "missing": ([claim(1, 0, A, A1, 1, 4)], at(5)),
            "expired": ([claim(1, 0, A, A1, 1, 4)], at(29)),
            "hijack_pr": ([claim(1, 0, A, A1, 1, 4), pr(2, 1, 55, "opened", A, A1)], at(29)),
            "incomplete": ([claim(1, 0, "", "", None, None)], at(1)),
        }
        self.assertEqual(sorted(cases), sorted(cl.STATES))
        for state, (events, now) in cases.items():
            report = state_of(events, now)
            self.assertEqual(report["state"], state)
            self.assertEqual(report["guidance"], cl.GUIDANCE[state])

    def test_the_first_valid_claim_wins_whatever_order_it_arrives_in(self):
        events = [claim(1, 0, A, A1, 1, 8), claim(2, 0, B, B1, 1, 8), note(3, 1, C, C1)]
        answers = set()
        for order in (events, events[::-1], [events[1], events[2], events[0]]):
            report = state_of(order, at(2))
            answers.add(cl.dumps({k: report[k] for k in ("state", "holder", "generation")}))
        self.assertEqual(len(answers), 1)
        self.assertEqual(state_of(events, at(2))["holder"]["executor"], A)

    def test_a_renewal_keeps_the_generation_and_a_handoff_raises_it(self):
        events = [claim(1, 0, A, A1, 1, 8), renew(2, 2, A, A1, 1, 12),
                  handoff(3, 4, A, A1, 1, B, B1, 2, 20)]
        report = state_of(events, at(5))
        self.assertEqual(report["holder"]["generation"], 2)
        self.assertEqual(report["generation"], 2)
        self.assertEqual([t["verdict"] for t in report["trace"]],
                         ["accepted", "renewed", "handed_off"])

    def test_the_old_executor_is_refused_for_every_reason(self):
        valid = state_of([claim(1, 0, A, A1, 1, 8)], at(1))
        past_due = state_of([claim(1, 0, A, A1, 1, 4)], at(5))
        lapsed = state_of([claim(1, 0, A, A1, 1, 4)], at(29))
        moved = state_of([claim(1, 0, A, A1, 1, 4), claim(2, 29, B, B1, 2, 40)], at(30))
        handed = state_of([claim(1, 0, A, A1, 1, 8), handoff(2, 2, A, A2, 1, A, A2, 2, 12)], at(3))
        anonymous = state_of([claim(1, 0, "", "", None, None)], at(1))
        unowned = state_of([note(1, 0)], at(1))
        table = [
            (unowned, B, B1, 1, "never_held"),
            (valid, A, A1, 2, "generation_mismatch"),
            (valid, B, B1, 1, "held_by_other"),
            (past_due, A, A1, 1, "lease_past_due"),
            (lapsed, A, A1, 1, "lease_ended"),
            (moved, A, A1, 1, "superseded"),
            (valid, A, A2, 1, "new_instance_cannot_inherit"),
            (handed, A, A1, 1, "superseded_by_own_newer_run"),
            (handed, A, A2, 1, "generation_mismatch"),
            (anonymous, "", "", None, "evidence_incomplete"),
        ]
        for report, executor, run, generation, reason in table:
            verdict = cl.resume_check(report, executor, run, generation)
            self.assertEqual((verdict["verdict"], verdict["reason"]), ("write_refused", reason))
            self.assertTrue(verdict["required_action"])
        allowed = cl.resume_check(valid, A, A1, 1)
        self.assertEqual(allowed["verdict"], "write_allowed")
        self.assertEqual(allowed["reason"], None)

    def test_identify_tells_an_old_instance_from_a_new_one(self):
        report = state_of([claim(1, 0, A, A1, 1, 8), handoff(2, 2, A, A2, 1, A, A2, 2, 12)], at(3))
        self.assertEqual(cl.identify(report, A, A1)["relation"], "self_old_instance")
        self.assertEqual(cl.identify(report, A, A2)["relation"], "self_current")
        self.assertFalse(cl.identify(report, A, A1)["may_write"])
        fresh = state_of([claim(1, 0, A, A1, 1, 8)], at(1))
        self.assertEqual(cl.identify(fresh, A, A2)["relation"], "self_new_instance")
        self.assertEqual(cl.identify(fresh, B, B1)["relation"], "other")
        self.assertEqual(cl.identify(fresh, A, A1)["relation"], "self_current")
        self.assertEqual(cl.identify(state_of([note(1, 0)], at(1)), A, A1)["relation"], "unowned")
        self.assertEqual(cl.identify(state_of([claim(1, 0, "", "", None, None)], at(1)), A, A1)["relation"],
                         "anonymous")
        # A holder that named itself without a generation is the holder, and still may not write.
        named = cl.identify(state_of([claim(1, 0, A, A1, None, 8)], at(1)), A, A1)
        self.assertEqual((named["relation"], named["may_write"]), ("self_current", False))
        self.assertEqual(cl.identify(state_of([claim(1, 0, A, A1, None, 8)], at(1)), B, B1)["relation"],
                         "other")

    def test_the_judge_reads_neither_the_clock_nor_the_environment(self):
        events = [claim(1, 0, A, A1, 1, 4), note(2, 5), claim(3, 8, B, B1, 2, 20)]
        first = cl.dumps(cl.judge(events, at(9)))
        before = os.environ.get("TZ")
        try:
            os.environ["TZ"] = "Asia/Shanghai"
            time.tzset()
            second = cl.dumps(cl.judge(events, at(9)))
        finally:
            if before is None:
                os.environ.pop("TZ", None)
            else:
                os.environ["TZ"] = before
            time.tzset()
        self.assertEqual(first, second)
        self.assertIn('"now": "2026-12-01T09:00:00Z"', first)

    def test_the_answer_is_byte_stable(self):
        events = replay.real_events()
        now = PROTOCOL["observation_time"]
        self.assertEqual(cl.dumps(cl.judge(events, now)), cl.dumps(cl.judge(events, now)))
        self.assertEqual(cl.dumps(cl.judge(events, now)), cl.dumps(cl.judge(events[::-1], now)))

    def test_a_record_the_host_did_not_place_changes_nothing(self):
        for missing in ("seq", "at", "work_item"):
            record = {k: v for k, v in claim(2, 0.5, A, A1, 1, 8).items() if k != missing}
            judgment = cl.judge([note(1, 0), record], at(1))
            self.assertEqual(judgment["items"][synthetic.WORK_ITEM]["state"], "open")
            self.assertEqual(len(judgment["ignored"]), 1)
            self.assertIn("no_" + {"seq": "canonical_position", "at": "server_time",
                                   "work_item": "work_item"}[missing],
                          judgment["ignored"][0]["reasons"])
        self.assertEqual(cl.judge(["not a record", 7], at(1))["ignored"][0]["reasons"],
                         ["not_an_object"])

    def test_the_same_event_id_in_two_work_items_is_two_events(self):
        events = [claim(1, 0, A, A1, 1, 8, event_id="e1"),
                  claim(1, 0, A, A1, 1, 8, event_id="e1", work_item="rec07#other")]
        judgment = cl.judge(events, at(1))
        self.assertEqual(sorted(judgment["items"]), ["rec07#demo", "rec07#other"])
        for report in judgment["items"].values():
            self.assertEqual(report["state"], "valid")

    def test_two_records_at_one_position_are_reported(self):
        events = [claim(1, 0, A, A1, 1, 8), claim(1, 0, B, B1, 1, 8)]
        report = state_of(events, at(1))
        self.assertTrue(any("share position 1" in w for w in report["warnings"]))
        self.assertEqual(report["state"], "valid")

    def test_an_unknown_policy_key_is_not_a_policy(self):
        with self.assertRaises(ValueError):
            cl.judge([claim(1, 0, A, A1, 1, 8)], at(1), {"ttl": "1h"})

    def test_the_policy_is_part_of_the_answer(self):
        events = [claim(1, 0, A, A1, 1, 4)]
        self.assertEqual(state_of(events, at(5))["state"], "missing")
        strict = cl.judge(events, at(5), {"probe_window": "1h", "missing_ceiling": "1h"})
        self.assertEqual(strict["items"][synthetic.WORK_ITEM]["state"], "expired")
        self.assertEqual(strict["policy"]["probe_window"], "1h")


class BoundaryTests(unittest.TestCase):
    def test_a_comment_is_not_a_lock(self):
        # Two comments written at the same moment, each on its own carrier: both are in the
        # stream. The judge can only order them by the position the host gave them.
        first = cl.comment_events(cl.render_comment(claim(1, 0, A, A1, 1, 8)), synthetic.WORK_ITEM,
                                  1, at(0), source="issue_comment", event_id="c1")
        second = cl.comment_events(cl.render_comment(claim(1, 0, B, B1, 1, 8)), synthetic.WORK_ITEM,
                                   1, at(0), source="pr_comment", event_id="c2")
        report = state_of(first + second, at(1))
        self.assertEqual(report["state"], "valid")
        self.assertEqual(len(report["trace"]), 2)
        self.assertTrue(any("share position 1" in w for w in report["warnings"]))

    def test_the_judge_cannot_tell_a_forged_record(self):
        # Whoever writes a handoff with the holder's fields is, to the judge, the holder.
        # Authenticating the executor is the host's job; the judge says so and does not do it.
        events = [claim(1, 0, A, A1, 1, 8), handoff(2, 2, A, A1, 1, B, B1, 2, 12)]
        report = state_of(events, at(3))
        self.assertEqual(report["holder"]["executor"], B)
        self.assertTrue(any("authenticates the executor" in line
                            for line in PROTOCOL["integration_boundaries"]))

    def test_the_judge_does_not_close_an_item_on_a_merge(self):
        events = [claim(1, 0, A, A1, 1, 8), pr(2, 1, 55, "opened", A, A1),
                  pr(3, 2, 55, "merged", A, A1)]
        report = state_of(events, at(3))
        self.assertEqual(report["state"], "valid")
        self.assertEqual([p["pr"] for p in report["merged_prs"]], [55])
        self.assertTrue(any("merged pull request does not close" in line
                            for line in PROTOCOL["not_guaranteed"]))


class RealHistoryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.built = ha.build("comments_only")
        cls.events = replay.real_events()
        cls.judgment = cl.judge(cls.events, PROTOCOL["observation_time"], replay.policy())
        cls.real = replay.run_real()

    def test_the_history_is_desensitized(self):
        text = (ROOT / "history" / "comments.jsonl").read_text(encoding="utf-8")
        self.assertNotRegex(text, RAW_DISPATCH)
        self.assertNotIn("Danceiny", text)
        self.assertNotRegex(text, r"[\w.+-]+@[\w-]+\.[a-z]{2,}")
        for row in ha.load_jsonl("comments.jsonl"):
            self.assertLessEqual(len(row["text"]), 401)
            self.assertEqual(sorted(row), ["at", "carrier", "comment_id", "text", "work_item"])
        for row in ha.load_jsonl("pulls.jsonl"):
            self.assertEqual(sorted(row), ["closed_at", "created_at", "head", "merged_at", "pr",
                                           "work_item"])

    def test_the_adapter_is_held_to_what_a_person_read(self):
        pulls = ha.load_jsonl("pulls.jsonl")
        for work_item, read in ANNOTATIONS["items"].items():
            claims = self.built[work_item]["claims"]
            self.assertEqual(len(claims), read["claims"], work_item)
            self.assertEqual(sum(1 for c in claims if c["reclaim"]), read["reclaims"], work_item)
            self.assertEqual([bool(c["run"]) for c in claims], read["runs_named"], work_item)
            self.assertEqual([c["branch_has_work"] for c in claims], read["branch_has_work"],
                             work_item)
            self.assertEqual(sorted(p["pr"] for p in pulls if p["work_item"] == work_item),
                             read["pulls"], work_item)
        self.assertGreaterEqual(len(ANNOTATIONS["items"]), 20)

    def test_the_annotated_checks_are_the_ones_the_adapter_makes(self):
        for mode in ha.MODES:
            self.assertEqual(ha.gone_comment_ids(mode), ANNOTATIONS["host_checks"]["comment_ids"])

    def test_no_real_claim_names_an_executor_a_generation_or_a_timeout(self):
        counts = self.real["counts"]
        self.assertEqual(counts["work_items"], 84)
        self.assertEqual(counts["claim_comments"], 111)
        self.assertEqual(counts["claims_naming_an_executor"], 0)
        self.assertEqual(counts["claims_naming_a_generation"], 0)
        self.assertEqual(counts["claims_naming_a_timeout"], 0)
        self.assertEqual(counts["claims_naming_a_run"], 42)
        self.assertEqual(counts["items_with_more_than_one_claim"], 22)

    def test_no_real_claim_is_valid_under_the_protocol(self):
        verdicts = set()
        for report in self.judgment["items"].values():
            for entry in report["trace"]:
                if entry["kind"] == "claim":
                    verdicts.add(entry["verdict"])
        self.assertNotIn("accepted", verdicts)
        self.assertEqual(verdicts, {"incomplete", "pending_probe", "refused"})
        for report in self.judgment["items"].values():
            self.assertEqual(report["may_write"], [])
            self.assertNotEqual(report["state"], "valid")

    def test_three_gone_statements_are_contradicted_by_the_stream(self):
        found = self.real["findings"]["gone_statements_contradicted_by_the_stream"]
        self.assertEqual([f["work_item"] for f in found], ["harness#18", "harness#28", "harness#35"])
        self.assertEqual([p["pr"] for p in found[0]["pull_requests"]], [55])
        self.assertEqual(found[0]["pull_requests"][0]["state"], "merged")
        self.assertEqual([p["pr"] for p in found[1]["pull_requests"]], [56, 58])
        self.assertEqual([p["pr"] for p in found[2]["pull_requests"]], [54])
        self.assertEqual(found[2]["pull_requests"][0]["state"], "open")

    def test_the_three_restarts_are_refused_in_both_readings(self):
        for mode in ha.MODES:
            rows = {r["work_item"]: r for r in self.real["modes"][mode]["reclaims"]
                    if r["work_item"] in ("harness#18", "harness#28", "harness#35")}
            self.assertEqual(sorted(rows), ["harness#18", "harness#28", "harness#35"])
            for row in rows.values():
                self.assertEqual(row["verdict"], "refused")
                self.assertIn("merged_pr_not_acknowledged", row["reasons"])

    def test_a_host_check_changes_one_reclaim_and_nothing_else(self):
        only = self.real["modes"]["comments_only"]["reclaims"]
        host = self.real["modes"]["host_checks"]["reclaims"]
        changed = [a["work_item"] for a, b in zip(only, host) if a["wait_hours"] != b["wait_hours"]]
        self.assertEqual(changed, ["harness#41"])
        row = next(r for r in host if r["work_item"] == "harness#41")
        self.assertEqual(row["wait_hours"], 0.0)
        self.assertEqual(next(r for r in only if r["work_item"] == "harness#41")["wait_hours"], 2.0)

    def test_every_real_reclaim_is_settled_within_the_probe_window_or_refused(self):
        expected = {"comments_only": (7, 6, 3), "host_checks": (8, 5, 3)}
        for mode, (at_once, later, refused) in expected.items():
            summary = self.real["modes"][mode]["summary"]["reclaims"]
            self.assertEqual(summary["claims"], 16)
            self.assertEqual((summary["effective_at_once"], summary["effective_after_waiting"],
                              summary["refused"]), (at_once, later, refused))
            self.assertEqual(at_once + later + refused, 16)
            self.assertLessEqual(summary["max_wait_hours"], 2.0)

    def test_branch_work_with_no_pull_request_is_invisible(self):
        found = self.real["findings"]["branch_work_with_no_pull_request"]
        self.assertEqual(sorted({f["work_item"] for f in found}), ["harness#235", "harness#271"])
        for row in found:
            self.assertEqual(row["pull_requests_open_at_that_time"], [])
        for work_item in ("harness#235", "harness#271"):
            report = self.judgment["items"][work_item]
            self.assertEqual(report["open_prs"], [])

    def test_reclaims_written_twice_are_settled_in_server_order(self):
        twice = self.real["findings"]["items_reclaimed_twice_within_minutes"]
        self.assertEqual([f["work_item"] for f in twice],
                         ["harness#233", "harness#234", "harness#235", "harness#266", "harness#271"])
        for mode in ha.MODES:
            rows = [r for r in self.real["modes"][mode]["reclaims"]
                    if r["work_item"] in {f["work_item"] for f in twice}]
            self.assertEqual(len(rows), 10)
            for first, second in zip(rows[0::2], rows[1::2]):
                self.assertEqual(first["work_item"], second["work_item"])
                self.assertEqual(first["wait_hours"], 0.0)
                self.assertEqual(second["wait_hours"], 2.0)
                self.assertGreater(second["at"], first["at"])

    def test_every_competing_claim_waits_for_the_bounded_check(self):
        for mode in ha.MODES:
            rows = self.real["modes"][mode]["competing_claims"]
            self.assertEqual(len(rows), 11)
            self.assertEqual({r["wait_hours"] for r in rows}, {2.0})
            self.assertEqual({r["verdict"] for r in rows}, {"incomplete"})

    def test_the_snapshot_at_the_observation_time(self):
        states = self.real["modes"]["comments_only"]["states_at_observation"]
        self.assertEqual(states["hijack_pr"], ["harness#327"])
        self.assertEqual(states["incomplete"], ["harness#419", "harness#420", "harness#421",
                                                "harness#427", "harness#433", "harness#435"])
        self.assertEqual(len(states["expired"]), 77)
        self.assertEqual(sorted(states), ["expired", "hijack_pr", "incomplete"])
        self.assertEqual(self.judgment["items"]["harness#327"]["open_prs"][0]["pr"], 403)
        self.assertFalse(self.judgment["items"]["harness#327"]["open_prs"][0]["covered_by_holder"])

    def test_real_and_synthetic_are_kept_apart(self):
        for event in self.events:
            self.assertTrue(event["work_item"].startswith("harness#"))
            self.assertRegex(event["event_id"], r"^gh-(comment|pr)-\d+#\w+$")
        for scenario in synthetic.SCENARIOS:
            for event in scenario["events"]:
                self.assertTrue(event["work_item"].startswith("rec07#"))

    def test_the_real_replay_is_deterministic(self):
        recorded = json.loads((RESULTS / "decision.json").read_text(encoding="utf-8"))
        self.assertEqual(replay.digest(), recorded["determinism"]["digest"])
        self.assertEqual(replay.digest_in_a_clean_process(), recorded["determinism"]["digest"])
        self.assertTrue(recorded["determinism"]["same"])

    def test_a_clean_environment_gives_the_same_bytes(self):
        script = ("import sys; sys.path.insert(0, sys.argv[1]); import replay, claim_lease as cl; "
                  "print(cl.dumps(replay.run_real()), end='')")
        env = {k: v for k, v in os.environ.items() if k not in ("PYTHONHASHSEED", "PYTHONPATH")}
        env["PYTHONHASHSEED"] = "777"
        out = subprocess.run([sys.executable, "-B", "-c", script, str(ROOT)], cwd="/", env=env,
                             capture_output=True, text=True, check=True)
        self.assertEqual(out.stdout, (RESULTS / "real-replay.json").read_text(encoding="utf-8"))

    def test_the_committed_results_are_what_a_fresh_run_writes(self):
        scenarios = replay.run_scenarios()
        real = replay.run_real()
        here = replay.digest()
        decision = replay.run_decision(scenarios, real, {
            "digest": here, "digest_in_a_clean_process": here, "same": True})
        for name, value in (("scenarios", scenarios), ("real-replay", real), ("decision", decision)):
            self.assertEqual(cl.dumps(value), (RESULTS / (name + ".json")).read_text(encoding="utf-8"),
                             name)

    def test_the_readme_names_only_what_exists(self):
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        defined = {name for klass in vars(sys.modules[__name__]).values()
                   if isinstance(klass, type) and issubclass(klass, unittest.TestCase)
                   for name in vars(klass) if name.startswith("test_")}
        named = set(re.findall(r"`(test_[a-z0-9_]+)`", readme))
        self.assertTrue(named)
        self.assertEqual(named - defined, set())
        table = readme.split("## 反例与回放", 1)[1].split("### 真实历史", 1)[0]
        cited = set(re.findall(r"`([a-z0-9_]+)`", table))
        scenarios = {s["name"] for s in synthetic.SCENARIOS}
        self.assertEqual(cited, scenarios)

    def test_the_results_carry_no_private_data(self):
        text = "".join((RESULTS / name).read_text(encoding="utf-8")
                       for name in ("scenarios.json", "real-replay.json", "decision.json"))
        self.assertNotRegex(text, RAW_DISPATCH)
        self.assertNotIn("Danceiny", text)
        self.assertNotRegex(text, r"/(?:Users|home)/[A-Za-z0-9._-]+/")


def main() -> int:
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    for klass, cases in groupby(flatten(loader), key=type):
        # A class fixture (setUpClass) runs once around its own tests, as a suite would run it.
        klass.setUpClass()
        try:
            for case in cases:
                result = unittest.TestResult()
                case.run(result)
                total += 1
                name = case.id().split(".")[-1]
                if result.wasSuccessful():
                    print(f"ok - {name}")
                else:
                    failed += 1
                    for _, trace in result.failures + result.errors:
                        print(f"not ok - {name}\n{trace}")
        finally:
            klass.tearDownClass()
    print(f"rec07 tests: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
