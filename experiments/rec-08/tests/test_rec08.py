#!/usr/bin/env python3
"""Tests for REC-08 (#503): the liveness classifier, the takeover watchdog, alerts,
redaction, the offline replay (synthetic + historical) and the isolated real execution.

What the tests hold the code to:
  * the four kinds and running, with precedence: delivery proof only from passed checks /
    delivered / done lane; tool-call count never proves delivery; result.is_error and non-zero
    exit are explicit errors; exit 0 without delivery is lost work;
  * alert first, once per execution instance (work_item, generation); deduplicated across
    repeated observations and across a restarted Watch loading the persistent log;
  * takeover only after the old process is confirmed ended and the backoff elapsed; backoff
    grows per generation and is capped; the generation budget is spent -> urgent escalation;
  * a live pid or an unconfirmed exit -> escalate only, never preempt, never two writers;
  * a human stop is never taken over; completed closes the item;
  * the previous round's record travels with the takeover, allow-listed and redacted;
  * prompt text, transcripts and credentials never appear in an alert, escalation, event,
    carried record or notify payload;
  * the offline replay: 33 synthetic counterexamples, 11 real historical episodes in two
    readings, deterministic bytes, no parallel writes, no leaks;
  * the historical replay is kept apart from the real child-process execution: real_exec.py
    runs 10 isolated real-process checks; both are counted separately.

Run: python3 experiments/rec-08/tests/test_rec08.py
Prints `ok - <name>` lines and a final `rec08 tests: N/N passed` summary.
Standard library Python 3.9+ only; no network, no clock of its own, never the real home.
"""
from __future__ import annotations

import ast
import builtins
import json
import os
import re
import subprocess
import sys
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

import history_adapter as ha  # noqa: E402
import liveness as lv  # noqa: E402
import real_exec  # noqa: E402
import replay  # noqa: E402
import synthetic  # noqa: E402

PROTOCOL = replay.load_protocol()
POLICY = replay.policy()
T0 = synthetic.T0


def at(minutes=0.0, seconds=0.0, hours=0.0):
    return synthetic.at(minutes=minutes, seconds=seconds, hours=hours)


def sig(generation=1, **fields):
    return synthetic.sig(generation=generation, **fields)


def watch(**kw):
    return lv.Watch(POLICY, work_item=synthetic.WORK_ITEM, **kw)


def kinds(events):
    return [e["kind"] for e in events]


class ProtocolTests(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        with open(os.path.join(ROOT, "results", "decision.json"), encoding="utf-8") as handle:
            recorded = json.load(handle)
        self.assertEqual(replay.sha256_file(os.path.join(ROOT, "protocol.json")),
                         recorded["protocol_sha256"])

    def test_the_policy_agrees_with_the_protocol(self):
        self.assertEqual(POLICY.as_dict(), PROTOCOL["policy"])
        self.assertEqual(sorted(PROTOCOL["policy"]), sorted(lv.DEFAULT_POLICY))
        self.assertEqual(POLICY.stall_after.total_seconds(), 1800)
        self.assertEqual(POLICY.max_generations, 3)

    def test_the_protocol_names_every_state(self):
        self.assertEqual(sorted(PROTOCOL["states"]), sorted(lv.STATES))
        self.assertEqual(len(PROTOCOL["failure_identity"]) > 20, True)
        self.assertGreaterEqual(len(PROTOCOL["integration_boundaries"]), 5)
        self.assertGreaterEqual(len(PROTOCOL["not_guaranteed"]), 4)

    def test_the_ignored_fields_match_the_code(self):
        self.assertEqual(sorted(PROTOCOL["signals"]["ignored_fields"]),
                         sorted(lv.IGNORED_SIGNAL_FIELDS))

    def test_the_redaction_rules_match_the_code(self):
        self.assertEqual(PROTOCOL["redaction"]["never_in"],
                         ["alert", "escalation", "takeover", "completed", "carried"])
        self.assertEqual(sorted(PROTOCOL["redaction"]["carried_record_fields"]),
                         sorted(lv.CARRIED_FIELDS))

    def test_the_failure_identity_is_one_execution_instance(self):
        self.assertEqual(lv.failure_key("rec08#demo", 2), "rec08#demo:g2")
        self.assertNotEqual(lv.failure_key("rec08#demo", 1), lv.failure_key("rec08#demo", 2))
        self.assertEqual(lv.alert_key("rec08#demo", 1), "alert:rec08#demo:g1")
        self.assertEqual(lv.escalation_key("rec08#demo", 1, "process_still_alive"),
                         "escalation:rec08#demo:g1:process_still_alive")
        self.assertEqual(lv.takeover_key("rec08#demo", 2), "takeover:rec08#demo:g2")

    def test_a_bad_policy_is_refused(self):
        for bad in ({"stall_after": "soon"}, {"backoff_base": "2"},
                    {"backoff_factor": 0}, {"max_generations": 0},
                    {"unknown_key": "1s"}):
            with self.assertRaises(ValueError, msg=repr(bad)):
                lv.Policy(**bad)

    def test_the_protocol_has_no_private_data(self):
        text = open(os.path.join(ROOT, "protocol.json"), encoding="utf-8").read()
        for pattern in (r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b", r"\b[0-9a-f]{24,}\b",
                        r"(?<![\w.])/(?:Users|home)/[\w.-]+/"):
            self.assertIsNone(re.search(pattern, text), pattern)


class TimeAndDurationTests(unittest.TestCase):
    def test_durations_parse_and_nothing_else_does(self):
        self.assertEqual(lv.parse_duration("30m").total_seconds(), 1800)
        self.assertEqual(lv.parse_duration("1h30m").total_seconds(), 5400)
        self.assertEqual(lv.parse_duration("7d").total_seconds(), 604800)
        for bad in ("", "30", "-1h", "1.5h", "abc", 30):
            with self.assertRaises(ValueError, msg=repr(bad)):
                lv.parse_duration(bad)

    def test_times_require_a_zone(self):
        self.assertEqual(lv.fmt_time(lv.parse_time("2026-12-27T16:00:00Z")),
                         "2026-12-27T16:00:00Z")
        self.assertEqual(lv.fmt_time(lv.parse_time("2026-12-27T20:00:00+04:00")),
                         "2026-12-27T16:00:00Z")
        for bad in ("", "2026-12-27", "2026-12-27T16:00:00", "yesterday", None, 7):
            with self.assertRaises(ValueError, msg=repr(bad)):
                lv.parse_time(bad)

    def test_backoff_grows_and_is_capped(self):
        self.assertEqual(POLICY.backoff(1).total_seconds(), 30)
        self.assertEqual(POLICY.backoff(2).total_seconds(), 60)
        self.assertEqual(POLICY.backoff(3).total_seconds(), 120)
        capped = lv.Policy(backoff_base="1h", backoff_factor=2, backoff_max="2h",
                           max_generations=5)
        self.assertEqual(capped.backoff(1).total_seconds(), 3600)
        self.assertEqual(capped.backoff(2).total_seconds(), 7200)
        self.assertEqual(capped.backoff(3).total_seconds(), 7200)


class ClassifierTests(unittest.TestCase):
    def classify(self, **fields):
        return lv.classify(sig(**fields), at(minutes=60), POLICY)

    def test_delivery_with_checks_passed_is_completed(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                checks_passed=True)
        self.assertEqual((verdict["state"], verdict["reason"]), ("completed", "delivery_proven"))

    def test_a_delivered_flag_is_completion(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True)
        self.assertEqual((verdict["state"], verdict["reason"]), ("completed", "delivery_proven"))

    def test_a_done_lane_standing_is_completion(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                lane_standing="done")
        self.assertEqual((verdict["state"], verdict["reason"]), ("completed", "delivery_proven"))

    def test_tool_calls_are_not_delivery_proof(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                tool_calls=9999, delivered=False, checks_passed=None)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("process_dead", "ended_without_delivery"))
        self.assertFalse(verdict["delivered"])

    def test_zero_tool_calls_with_passed_checks_completes(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                checks_passed=True, tool_calls=0)
        self.assertEqual(verdict["state"], "completed")

    def test_failed_checks_void_a_delivery_claim(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                delivered=True, checks_passed=False, lane_standing="done")
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("process_dead", "ended_without_delivery"))
        self.assertFalse(verdict["delivered"])

    def test_a_lane_not_done_is_not_delivery(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                lane_standing="not done")
        self.assertEqual(verdict["state"], "process_dead")

    def test_result_is_error_with_exit_zero_is_explicit_error(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                result_is_error=True)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("explicit_error", "result_is_error"))

    def test_result_is_error_wins_over_delivery(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0,
                                result_is_error=True, delivered=True, checks_passed=True)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("explicit_error", "result_is_error"))

    def test_non_zero_exit_is_explicit_error(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=2)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("explicit_error", "non_zero_exit"))

    def test_error_reported_is_explicit_error(self):
        verdict = self.classify(pid_alive=True, error_reported=True, last_progress_at=at(minutes=59))
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("explicit_error", "error_reported"))

    def test_error_precedence_is_result_then_exit_then_reported(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=3,
                                result_is_error=True, error_reported=True)
        self.assertEqual(verdict["error_signal"], "result_is_error")
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=3,
                                error_reported=True)
        self.assertEqual(verdict["error_signal"], "non_zero_exit")

    def test_exit_zero_without_delivery_is_lost_work(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=0)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("process_dead", "ended_without_delivery"))

    def test_a_signalled_process_without_exit_code_is_process_dead(self):
        verdict = self.classify(pid_alive=False, exit_confirmed=True, exit_code=None)
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("process_dead", "process_gone"))

    def test_an_interrupted_lane_is_process_dead(self):
        verdict = self.classify(lane_standing="interrupted")
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("process_dead", "process_gone"))

    def test_a_live_pid_overrides_a_confirmed_exit(self):
        verdict = self.classify(pid_alive=True, exit_confirmed=True, exit_code=1)
        self.assertEqual(verdict["state"], "explicit_error")
        self.assertFalse(verdict["ended_confirmed"])

    def test_silence_past_the_stall_window_is_no_progress(self):
        verdict = self.classify(pid_alive=True, started_at=at(0), last_progress_at=at(minutes=10))
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("no_progress", "silent_past_stall"))
        self.assertEqual(verdict["silence_seconds"], 3000)

    def test_exactly_the_stall_window_is_no_progress(self):
        verdict = self.classify(pid_alive=True, last_progress_at=at(minutes=30))
        self.assertEqual(verdict["state"], "no_progress")
        verdict = self.classify(pid_alive=True, last_progress_at=at(minutes=30, seconds=1))
        self.assertEqual(verdict["state"], "running")

    def test_progress_within_the_window_is_running(self):
        verdict = self.classify(pid_alive=True, last_progress_at=at(minutes=50))
        self.assertEqual((verdict["state"], verdict["reason"]),
                         ("running", "progress_within_stall"))

    def test_lane_updated_is_the_reference_when_progress_is_missing(self):
        verdict = self.classify(pid_alive=True, last_progress_at=None,
                                lane_updated_at=at(minutes=50))
        self.assertEqual(verdict["silence_reference"], "lane_updated_at")
        self.assertEqual(verdict["silence_seconds"], 600)
        self.assertEqual(verdict["state"], "running")

    def test_started_at_is_the_last_reference(self):
        verdict = self.classify(pid_alive=True, started_at=at(0), last_progress_at=None,
                                lane_updated_at=None)
        self.assertEqual(verdict["silence_reference"], "started_at")
        self.assertEqual(verdict["silence_seconds"], 3600)
        self.assertEqual(verdict["state"], "no_progress")

    def test_no_reference_time_stays_running(self):
        verdict = self.classify(pid_alive=True, started_at=None, last_progress_at=None,
                                lane_updated_at=None)
        self.assertEqual((verdict["state"], verdict["reason"]), ("running", "no_reference_time"))
        self.assertIsNone(verdict["silence_seconds"])

    def test_the_classifier_is_pure_and_deterministic(self):
        signal = sig(pid_alive=True, last_progress_at=at(minutes=10))
        first = lv.dumps(lv.classify(signal, at(minutes=60), POLICY))
        for _ in range(3):
            self.assertEqual(lv.dumps(lv.classify(signal, at(minutes=60), POLICY)), first)

    def test_ignored_fields_do_not_change_a_verdict(self):
        clean = sig(pid_alive=False, exit_confirmed=True, exit_code=0, checks_passed=True)
        noisy = dict(clean, prompt="SECRET PROMPT", transcript="x", argv=["a"], env={"K": "V"},
                     stdout="o", stderr="e", command="rm -rf /", output="out",
                     messages=[{"role": "user", "content": "hi"}])
        self.assertEqual(lv.dumps(lv.classify(clean, at(minutes=60), POLICY)),
                         lv.dumps(lv.classify(noisy, at(minutes=60), POLICY)))
        self.assertEqual(lv.classify(noisy, at(minutes=60), POLICY)["state"], "completed")

    def test_a_malformed_signal_is_named(self):
        cases = [
            ("not a dict", "not_an_object"),
            ({"work_item": "rec08#demo", "generation": 0}, "generation_not_positive_integer"),
            ({"work_item": "48213", "generation": 1}, "work_item_pid_like"),
            ({"work_item": "/tmp/x", "generation": 1}, "work_item_path_like"),
            ({"work_item": "a@b", "generation": 1}, "work_item_account_like"),
            ({"work_item": "rec08#demo", "generation": 1, "run": "48213"}, "run_pid_like"),
            ({"work_item": "rec08#demo", "generation": 1, "pid_alive": "yes"},
             "pid_alive_not_boolean"),
            ({"work_item": "rec08#demo", "generation": 1, "exit_code": "zero"},
             "exit_code_not_integer"),
            ({"work_item": "rec08#demo", "generation": 1, "tool_calls": -1},
             "tool_calls_not_non_negative_integer"),
            ({"work_item": "rec08#demo", "generation": 1, "last_progress_at": "yesterday"},
             "last_progress_at_not_rfc3339_with_zone"),
        ]
        for bad, reason in cases:
            self.assertEqual(lv.signal_problem(bad), reason, repr(bad))
        self.assertEqual(lv.signal_problem(sig()), "")
        self.assertEqual(lv.signal_problem(sig(tool_calls=True)), "tool_calls_not_non_negative_integer")


class RedactionTests(unittest.TestCase):
    def test_every_credential_shape_is_redacted(self):
        secrets = [
            "sk-proj-abcdefgh12345678",
            "ghp_abcdefgh12345678",
            "github_pat_11ABCDEFG_abcdefgh12345678",
            "AKIAABCDEFGHIJKLMNOP",
            "xoxb-12345-abcdef",
            "https://user:hunter2@example.com/repo",
            "Authorization: Bearer abcdef123456",
            "password=hunter2",
            "api_key: abcd1234",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
        ]
        for secret in secrets:
            out = lv.redact("failed while doing x: " + secret + " then done")
            self.assertIn("[redacted]", out, secret)
            for needle in ("sk-proj", "ghp_", "github_pat_", "AKIA", "xoxb-", "hunter2",
                           "abcdef123456", "MIIEowIBAAKCAQEA"):
                self.assertNotIn(needle, out, (secret, out))

    def test_redacted_text_is_one_line_and_bounded(self):
        out = lv.redact("a\nb\tc " + "x" * 500)
        self.assertNotIn("\n", out)
        self.assertNotIn("\t", out)
        self.assertLessEqual(len(out), lv.REDACT_LIMIT)
        self.assertEqual(lv.redact(None), "")
        self.assertEqual(lv.redact("  "), "")

    def test_a_plain_sentence_survives_redaction(self):
        self.assertEqual(lv.redact("worker exited with code 3"), "worker exited with code 3")

    def test_redaction_hits_detects_what_redact_removes(self):
        raw = "token=supersecretvalue123456"
        self.assertTrue(lv.redaction_hits(raw))
        self.assertEqual(lv.redaction_hits(lv.redact(raw)), [])

    def test_the_carried_record_is_an_allow_list(self):
        protocol = sig(pid_alive=False, exit_confirmed=True, exit_code=1,
                       prompt="PROMPT-CANARY", transcript="TRANS", argv=["x"],
                       env={"KEY": "sk-abcdefgh12345678"},
                       note="error token=sk-abcdefgh12345678")
        verdict = lv.classify(protocol, at(minutes=60), POLICY)
        verdict["exit_code"] = protocol["exit_code"]
        verdict["result_is_error"] = protocol["result_is_error"]
        carried = lv.carried_record(protocol, verdict, ended_at=at(minutes=60))
        self.assertEqual(sorted(carried), sorted(lv.CARRIED_FIELDS))
        text = lv.dumps(carried)
        for forbidden in ("PROMPT-CANARY", "TRANS", "sk-abcdefgh", "prompt", "transcript",
                          "argv", "env"):
            self.assertNotIn(forbidden, text)

    def test_the_notify_payload_carries_no_prompt_or_credentials(self):
        record = lv.event("alert", "alert:rec08#demo:g1", at(0), "rec08#demo", 1,
                          "explicit_error", "non_zero_exit",
                          "executor lost", "body sk-abcdefgh12345678\nsecond line")
        payload = lv.notify_payload(record)
        self.assertEqual(payload["key"], "alert:rec08#demo:g1")
        self.assertEqual(sorted(payload), sorted([
            "at", "body", "engineer", "generation", "key", "kind", "project", "request",
            "task", "title", "urgent"]))
        self.assertNotIn("sk-abcdefgh", payload["body"])
        self.assertIn("[redacted]", payload["body"])


class WatchTests(unittest.TestCase):
    def test_a_lost_executor_alerts_first_then_waits_and_takes_over(self):
        w = watch()
        report = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1,
                               tool_calls=7), at(minutes=60))
        self.assertEqual(report["action"], "alerted_wait_backoff")
        self.assertEqual(kinds(report["events"]), ["alert"])
        self.assertEqual(w.pending["due_at"], at(minutes=60, seconds=30))
        self.assertFalse(w.may_write(1))  # pending: nobody writes
        self.assertFalse(w.may_write(2))
        # before the backoff: nothing happens
        early = w.tick(at(minutes=60, seconds=29))
        self.assertEqual(early["action"], "wait_backoff")
        self.assertEqual(w.active_generation, 1)
        # at the due time: takeover, generation 2 writes, generation 1 never again
        taken = w.tick(at(minutes=60, seconds=30))
        self.assertEqual(taken["action"], "take_over")
        self.assertEqual(w.active_generation, 2)
        self.assertTrue(w.may_write(2))
        self.assertFalse(w.may_write(1))
        self.assertEqual(taken["takeover"]["carried"]["generation"], 1)
        self.assertEqual(taken["takeover"]["carried"]["tool_calls"], 7)

    def test_a_takeover_emitted_by_observe_runs_when_due(self):
        w = watch()
        w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(minutes=0))
        self.assertEqual(w.tick(at(seconds=30))["action"], "take_over")
        # A fresh scenario: observing at/after due time fires the takeover in the same report.
        w2 = watch()
        first = w2.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        self.assertEqual(first["action"], "alerted_wait_backoff")

    def test_the_same_failure_alerts_only_once(self):
        w = watch()
        first = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        self.assertEqual(first["action"], "alerted_wait_backoff")
        for second in (5, 10, 20):
            again = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1),
                              at(seconds=second))
            self.assertEqual(again["action"], "suppressed")
            self.assertEqual([s["reason"] for s in again["suppressed"]], ["duplicate_failure"])
            self.assertEqual(again["events"], [])
        self.assertEqual(sum(1 for e in w.events if e["kind"] == "alert"), 1)
        self.assertEqual(w.pending["due_at"], at(seconds=30))

    def test_a_restarted_watch_restores_its_state_from_the_persistent_keys(self):
        log = lv.EventLog(os.path.join(_tmpdir(), "restore-log.jsonl"))
        w = watch()
        log.append(w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1),
                             at(seconds=0))["events"])
        log.append(w.tick(at(seconds=30))["events"])
        restarted = lv.Watch(POLICY, work_item=synthetic.WORK_ITEM, seen_keys=log.keys)
        self.assertEqual(restarted.active_generation, 2)
        self.assertIn(1, restarted.alerted)
        self.assertIn(2, restarted.taken_over)
        self.assertFalse(restarted.closed)

        closed_log = lv.EventLog(os.path.join(_tmpdir(), "closed-log.jsonl"))
        done = watch()
        closed_log.append(done.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0,
                                           checks_passed=True), at(seconds=0))["events"])
        reopened = lv.Watch(POLICY, work_item=synthetic.WORK_ITEM, seen_keys=closed_log.keys)
        self.assertTrue(reopened.closed)
        self.assertFalse(reopened.may_write(1))

    def test_a_restarted_watch_does_not_realert_the_same_failure(self):
        w = watch()
        first = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        log = lv.EventLog(os.path.join(_tmpdir(), "events.jsonl"))
        log.append(first["events"])
        restarted = lv.Watch(POLICY, work_item=synthetic.WORK_ITEM, seen_keys=log.keys)
        again = restarted.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1),
                                  at(seconds=5))
        self.assertEqual(again["action"], "suppressed")
        self.assertEqual([s["reason"] for s in again["suppressed"]], ["duplicate_failure"])
        self.assertEqual(again["events"], [])

    def test_a_restarted_watch_does_not_spawn_a_second_writer(self):
        w = watch()
        log = lv.EventLog(os.path.join(_tmpdir(), "takeover-log.jsonl"))
        first = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        log.append(first["events"])
        taken = w.tick(at(seconds=30))
        log.append(taken["events"])
        # A restarted Watch loads the persistent keys, receives the same lost signal and reaches
        # the same due time: the takeover is already in the log, so it is suppressed and the
        # active generation is adopted without a second writer.
        restarted = lv.Watch(POLICY, work_item=synthetic.WORK_ITEM, seen_keys=log.keys)
        again = restarted.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1),
                                  at(seconds=31))
        self.assertEqual(again["action"], "suppressed")
        self.assertIsNone(again["takeover"])
        self.assertEqual(restarted.active_generation, 2)
        self.assertEqual(again["events"], [])
        self.assertIn("stale_generation", [s["reason"] for s in again["suppressed"]])
        # Nothing to tick: no pending takeover survived the restart, and a generation 1 report can
        # never spawn a generation 3.
        retick = restarted.tick(at(seconds=32))
        self.assertEqual(retick["action"], "none")
        self.assertIsNone(retick["takeover"])
        self.assertEqual(restarted.active_generation, 2)
        self.assertFalse(restarted.may_write(1))
        self.assertTrue(restarted.may_write(2))
        self.assertEqual(len([e for e in log.events if e["kind"] == "takeover"]), 1)

    def test_a_second_failure_is_a_new_execution_instance(self):
        w = watch()
        w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        w.tick(at(seconds=30))
        w.observe(sig(generation=2, pid_alive=True, last_progress_at=at(seconds=35)),
                  at(seconds=36))
        second = w.observe(sig(generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
                           at(seconds=40))
        self.assertEqual(second["action"], "alerted_wait_backoff")
        self.assertEqual([e["key"] for e in w.events if e["kind"] == "alert"],
                         ["alert:rec08#demo:g1", "alert:rec08#demo:g2"])
        self.assertEqual(w.pending["due_at"], at(seconds=100))  # 40 + 60

    def test_backoff_doubles_per_generation(self):
        w = watch()
        w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        self.assertEqual(w.pending["due_at"], at(seconds=30))
        w.tick(at(seconds=30))
        w.observe(sig(generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
                  at(minutes=1))
        self.assertEqual(w.pending["due_at"], at(minutes=2))
        w.tick(at(minutes=2))
        w.observe(sig(generation=3, pid_alive=False, exit_confirmed=True, exit_code=1),
                  at(minutes=3))
        # generation 3 is the budget: urgent escalation, no takeover
        self.assertEqual(w.active_generation, 3)
        self.assertIsNone(w.pending)
        escalations = [e for e in w.events if e["kind"] == "escalation"]
        self.assertEqual(escalations[-1]["reason"], "budget_exhausted")
        self.assertTrue(escalations[-1]["urgent"])
        self.assertEqual(w.tick(at(minutes=20))["action"], "none")
        self.assertEqual(w.active_generation, 3)

    def test_stale_signal_after_takeover_changes_nothing(self):
        w = watch()
        w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        w.tick(at(seconds=30))
        stale = w.observe(sig(generation=1, pid_alive=False, exit_confirmed=True, exit_code=1),
                          at(seconds=40))
        self.assertEqual(stale["action"], "suppressed")
        self.assertEqual([s["reason"] for s in stale["suppressed"]], ["stale_generation"])
        self.assertEqual(stale["events"], [])
        self.assertEqual(w.active_generation, 2)
        self.assertTrue(w.may_write(2))

    def test_a_future_generation_is_refused(self):
        w = watch()
        future = w.observe(sig(generation=2, pid_alive=False, exit_confirmed=True, exit_code=1),
                           at(seconds=0))
        self.assertEqual(future["action"], "refused")
        self.assertEqual([r["reason"] for r in future["refused"]], ["future_generation"])
        self.assertEqual(w.active_generation, 1)
        self.assertEqual(w.events, [])

    def test_another_work_item_is_refused(self):
        w = watch()
        other = w.observe(sig(work_item="rec08#other", pid_alive=False, exit_confirmed=True,
                              exit_code=1), at(seconds=0))
        self.assertEqual(other["action"], "refused")
        self.assertEqual([r["reason"] for r in other["refused"]], ["another_work_item"])

    def test_a_malformed_signal_is_refused_and_changes_nothing(self):
        w = watch()
        bad = w.observe(sig(generation=0), at(seconds=0))
        self.assertEqual(bad["action"], "refused")
        self.assertEqual(bad["refused"][0]["reason"],
                         "malformed_signal:generation_not_positive_integer")
        self.assertEqual(w.events, [])
        self.assertEqual(w.active_generation, 1)

    def test_unconfirmed_exit_escalates_and_never_preempts(self):
        w = watch()
        report = w.observe(sig(pid_alive=True, started_at=at(0), last_progress_at=at(minutes=10)),
                           at(minutes=60))
        self.assertEqual(report["classification"]["state"], "no_progress")
        self.assertEqual(report["action"], "escalated")
        self.assertEqual(kinds(report["events"]), ["alert", "escalation"])
        self.assertEqual(report["events"][1]["reason"], "process_still_alive")
        self.assertIsNone(w.pending)
        self.assertEqual(w.active_generation, 1)
        self.assertTrue(w.may_write(1))
        self.assertEqual(w.tick(at(minutes=120))["action"], "none")

    def test_unknown_pid_and_no_exit_is_escalated_exit_unconfirmed(self):
        w = watch()
        report = w.observe(sig(pid_alive=None, exit_confirmed=None, exit_code=None,
                               last_progress_at=at(minutes=10)), at(minutes=60))
        self.assertEqual(report["classification"]["state"], "no_progress")
        self.assertEqual(report["action"], "escalated")
        self.assertEqual(report["events"][1]["reason"], "exit_unconfirmed")
        self.assertIsNone(w.pending)
        again = w.observe(sig(pid_alive=None, exit_confirmed=None, exit_code=None,
                              last_progress_at=at(minutes=10)), at(minutes=61))
        self.assertEqual(again["action"], "suppressed")
        self.assertEqual(sorted(s["reason"] for s in again["suppressed"]),
                         ["duplicate_escalation", "duplicate_failure"])
        self.assertEqual(again["events"], [])

    def test_a_human_stop_is_never_taken_over(self):
        w = watch()
        report = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1,
                               explicit_stop=True), at(minutes=60))
        self.assertEqual(report["action"], "escalated")
        self.assertEqual([e["reason"] for e in w.events if e["kind"] == "escalation"],
                         ["human_stopped"])
        self.assertIsNone(w.pending)
        self.assertFalse(w.may_write(1))
        stopped = watch()
        report = stopped.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0,
                                     lane_standing="stopped"), at(minutes=60))
        self.assertEqual(report["action"], "escalated")
        self.assertEqual(report["events"][1]["reason"], "human_stopped")
        self.assertIsNone(stopped.pending)

    def test_delivered_with_error_escalates_never_takes_over(self):
        w = watch()
        report = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0,
                               result_is_error=True, delivered=True, checks_passed=True),
                           at(minutes=60))
        self.assertEqual(report["classification"]["state"], "explicit_error")
        self.assertEqual(report["action"], "escalated")
        self.assertEqual([e["reason"] for e in w.events if e["kind"] == "escalation"],
                         ["delivered_with_error"])
        self.assertIsNone(w.pending)
        self.assertFalse(w.may_write(1))

    def test_completed_closes_the_item(self):
        w = watch()
        report = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0,
                               checks_passed=True), at(minutes=60))
        self.assertEqual(report["action"], "completed")
        self.assertEqual(kinds(report["events"]), ["completed"])
        self.assertTrue(w.closed)
        self.assertFalse(w.may_write(1))
        later = w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(minutes=61))
        self.assertEqual(later["action"], "suppressed")
        self.assertEqual([s["reason"] for s in later["suppressed"]], ["already_closed"])
        self.assertEqual(later["events"], [])
        # a second completion is not emitted twice
        w2 = watch()
        w2.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True),
                   at(minutes=0))
        again = w2.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=0, delivered=True),
                           at(minutes=1))
        self.assertEqual(again["action"], "suppressed")
        self.assertEqual(len([e for e in w2.events if e["kind"] == "completed"]), 1)

    def test_running_cancels_a_pending_takeover(self):
        w = watch()
        w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
        self.assertIsNotNone(w.pending)
        back = w.observe(sig(pid_alive=True, exit_confirmed=None, exit_code=None,
                             last_progress_at=at(seconds=9)), at(seconds=10))
        self.assertEqual(back["action"], "running")
        self.assertIsNone(w.pending)
        self.assertTrue(w.may_write(1))
        self.assertEqual(w.tick(at(seconds=31))["action"], "none")
        self.assertEqual(w.active_generation, 1)

    def test_may_write_is_only_the_active_generation(self):
        w = watch()
        self.assertTrue(w.may_write(1))
        self.assertFalse(w.may_write(2))
        w.observe(sig(run="run-1", pid_alive=True, last_progress_at=at(0)), at(seconds=1))
        self.assertTrue(w.may_write(1, "run-1"))
        self.assertFalse(w.may_write(1, "run-other"))
        w.observe(sig(run="run-1", pid_alive=False, exit_confirmed=True, exit_code=1),
                  at(seconds=2))
        self.assertFalse(w.may_write(1))        # ended, pending takeover
        w.tick(at(seconds=32))
        self.assertFalse(w.may_write(1))
        self.assertTrue(w.may_write(2))

    def test_the_watch_reads_no_clock_opens_no_file_and_starts_no_process(self):
        def refuse(*args, **kwargs):
            raise AssertionError("the judge opened a file or started a process")

        with mock.patch.object(builtins, "open", refuse), \
                mock.patch.object(os, "open", refuse), \
                mock.patch.object(subprocess, "Popen", refuse), \
                mock.patch.object(subprocess, "run", refuse), \
                mock.patch.object(os, "system", refuse):
            w = watch()
            w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=0))
            w.tick(at(seconds=30))
            w.observe(sig(generation=2, pid_alive=False, exit_confirmed=True, exit_code=0,
                          checks_passed=True), at(seconds=31))
        self.assertEqual(w.active_generation, 2)
        self.assertTrue(w.closed)
        self.assertEqual([e["kind"] for e in w.events], ["alert", "takeover", "completed"])

    def test_the_watch_is_deterministic(self):
        def run():
            w = watch()
            w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1, note="x"),
                      at(seconds=0))
            w.observe(sig(pid_alive=False, exit_confirmed=True, exit_code=1), at(seconds=5))
            w.tick(at(seconds=30))
            return lv.dumps(w.events), lv.dumps(w.suppressed)
        self.assertEqual(run(), run())


class EventLogTests(unittest.TestCase):
    def test_an_event_is_written_once_per_key(self):
        path = os.path.join(_tmpdir(), "log.jsonl")
        log = lv.EventLog(path)
        record = lv.event("alert", "alert:rec08#demo:g1", at(0), "rec08#demo", 1,
                          "process_dead", "process_gone", "t", "m")
        self.assertEqual(len(log.append([record])), 1)
        self.assertEqual(log.append([record]), [])
        reloaded = lv.EventLog(path)
        self.assertEqual(reloaded.append([record]), [])
        lines = [line for line in open(path, encoding="utf-8").read().splitlines() if line]
        self.assertEqual(len(lines), 1)
        self.assertEqual(json.loads(lines[0])["key"], "alert:rec08#demo:g1")

    def test_events_persist_and_can_be_listed_by_kind(self):
        path = os.path.join(_tmpdir(), "log2.jsonl")
        log = lv.EventLog(path)
        log.append([
            lv.event("alert", "alert:w:g1", at(0), "w", 1, "explicit_error", "non_zero_exit",
                     "t", "m"),
            lv.event("takeover", "takeover:w:g2", at(1), "w", 2, "takeover", "r", "t", "m"),
        ])
        reloaded = lv.EventLog(path)
        self.assertEqual([e["kind"] for e in reloaded.of_kind("alert")], ["alert"])
        self.assertEqual(len(reloaded.of_kind("takeover")), 1)


class SyntheticScenarioTests(unittest.TestCase):
    def test_every_synthetic_scenario_matches_its_expectation(self):
        scenarios = replay.run_scenarios()
        self.assertEqual(scenarios["total"], len(synthetic.SCENARIOS))
        for scenario in scenarios["scenarios"]:
            for check in scenario["checks"]:
                self.assertTrue(check["ok"], (scenario["name"], check["index"],
                                              check["problems"]))
        self.assertEqual(scenarios["passed"], scenarios["total"])
        self.assertEqual(scenarios["failed"], [])

    def test_the_synthetic_scenarios_cover_every_state_and_action(self):
        states, actions, reasons, escalations, suppressed, refused = set(), set(), set(), set(), \
            set(), set()
        for scenario in synthetic.SCENARIOS:
            for step in scenario["steps"]:
                expect = step.get("expect", {})
                if "state" in expect:
                    states.add(expect["state"])
                    reasons.add((expect["state"], expect.get("reason")))
                if "action" in expect:
                    actions.add(expect["action"])
                escalations.update(expect.get("escalation_reasons", []))
                suppressed.update(expect.get("suppressed", []))
                refused.update(expect.get("refused", []))
        self.assertEqual(states, set(lv.STATES))
        self.assertIn(("completed", "delivery_proven"), reasons)
        self.assertIn(("explicit_error", "result_is_error"), reasons)
        self.assertIn(("explicit_error", "non_zero_exit"), reasons)
        self.assertIn(("process_dead", "ended_without_delivery"), reasons)
        self.assertIn(("process_dead", "process_gone"), reasons)
        self.assertIn(("no_progress", "silent_past_stall"), reasons)
        self.assertIn(("running", "progress_within_stall"), reasons)
        self.assertIn(("running", "no_reference_time"), reasons)
        for action in ("alerted_wait_backoff", "take_over", "escalated", "suppressed", "refused",
                       "completed", "running", "wait_backoff", "none"):
            self.assertIn(action, actions)
        self.assertEqual(escalations, {"process_still_alive", "exit_unconfirmed",
                                       "human_stopped", "budget_exhausted",
                                       "delivered_with_error"})
        self.assertTrue({"stale_generation", "duplicate_failure", "already_closed",
                         "duplicate_escalation"} <= suppressed)
        self.assertTrue(any(r.startswith("malformed_signal:") for r in refused))
        self.assertTrue({"another_work_item", "future_generation"} <= refused)

    def test_no_scenario_produced_a_parallel_write(self):
        for scenario in replay.run_scenarios()["scenarios"]:
            self.assertEqual(scenario["parallel_writes"], 0, scenario["name"])

    def test_no_synthetic_event_leaks_a_prompt_or_credential(self):
        scenarios = replay.run_scenarios()
        for scenario in scenarios["scenarios"]:
            for record in scenario["events"]:
                text = lv.dumps(record)
                for needle in (replay.PROMPT_CANARY, replay.TRANSCRIPT_CANARY,
                               replay.SECRET_CANARY, "sk-"):
                    self.assertNotIn(needle, text, scenario["name"])

    def test_every_takeover_carries_the_previous_round_record(self):
        scenarios = replay.run_scenarios()
        takeovers = [e for s in scenarios["scenarios"] for e in s["events"]
                     if e["kind"] == "takeover"]
        self.assertEqual(len(takeovers), 11)
        for event in takeovers:
            self.assertIn("carried", event)
            self.assertEqual(sorted(event["carried"]), sorted(lv.CARRIED_FIELDS))
            self.assertEqual(event["generation"], event["carried"]["generation"] + 1)
            self.assertEqual(event["previous_generation"], event["carried"]["generation"])
            self.assertTrue(event["carried"]["ended_at"])
            self.assertEqual(event["carried"]["delivered"], False)

    def test_an_alert_always_precedes_the_decision_for_the_same_failure(self):
        for scenario in replay.run_scenarios()["scenarios"]:
            seen = {}
            for event in scenario["events"]:
                key = (event["work_item"], event["generation"])
                if event["kind"] == "alert":
                    seen.setdefault(key, event["at"])
                elif event["kind"] == "escalation":
                    self.assertIn(key, seen, (scenario["name"], event["key"]))
                    self.assertLessEqual(seen[key], event["at"])
                elif event["kind"] == "takeover":
                    previous = (event["work_item"], event["previous_generation"])
                    self.assertIn(previous, seen, (scenario["name"], event["key"]))

    def test_every_event_key_is_unique_in_its_scenario(self):
        for scenario in replay.run_scenarios()["scenarios"]:
            keys = [e["key"] for e in scenario["events"]]
            self.assertEqual(len(keys), len(set(keys)), scenario["name"])


class HistoryTests(unittest.TestCase):
    def test_the_history_episodes_are_derived_from_the_record(self):
        document = ha.load()
        self.assertEqual(document["schema"], "harness.rec08.history/v1")
        self.assertEqual(document["counts"]["items_with_gone_statement"],
                         len(document["episodes"]))
        self.assertEqual(len(document["episodes"]), 11)
        self.assertEqual(document["counts"]["gone_claims"], 16)
        self.assertEqual(document["counts"]["work_items"], 84)
        self.assertEqual(document["counts"]["claims"], 111)
        self.assertEqual(document["counts"]["host_checked_gone_claims"], 16)

    def test_the_history_holds_no_private_data(self):
        text = open(os.path.join(ROOT, "history", "episodes.json"), encoding="utf-8").read()
        for pattern in (r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b",
                        r"\b[0-9a-f]{24,}\b", r"(?<![\w.])/(?:Users|home)/[\w.-]+/",
                        r"dispatch-[0-9a-f]{8}"):
            self.assertIsNone(re.search(pattern, text), pattern)

    def test_comments_only_never_confirms_exit_and_so_never_takes_over(self):
        history = replay.run_history()
        summary = history["summary"]["comments_only"]
        self.assertEqual(summary["takeovers"], 0)
        self.assertEqual(summary["items_with_takeover"], 0)
        self.assertEqual(summary["items_escalated_only"], 11)
        self.assertEqual(summary["alerts"], 11)
        self.assertEqual(summary["escalations"], 11)
        for row in history["modes"]["comments_only"]:
            for event in row["events"]:
                self.assertNotEqual(event["kind"], "takeover")

    def test_host_checks_confirms_exit_and_takes_over_the_same_work_item(self):
        history = replay.run_history()
        summary = history["summary"]["host_checks"]
        self.assertEqual(summary["items_with_takeover"], 11)
        self.assertEqual(summary["items_escalated_only"], 0)
        self.assertEqual(summary["takeovers"], 16)
        self.assertEqual(summary["alerts"], 16)
        self.assertEqual(summary["escalations"], 0)
        for row in history["modes"]["host_checks"]:
            self.assertEqual(row["final_generation"], row["takeovers"] + 1)
            self.assertEqual(row["max_writable_at_once"], 1)
            for event in row["events"]:
                if event["kind"] == "takeover":
                    self.assertEqual(sorted(event["carried"]), sorted(lv.CARRIED_FIELDS))

    def test_a_work_item_with_two_gone_reclaims_has_a_second_failure(self):
        history = replay.run_history()
        row = [r for r in history["modes"]["host_checks"] if r["work_item"] == "harness#233"][0]
        self.assertEqual(row["takeovers"], 2)
        alerts = [e["key"] for e in row["events"] if e["kind"] == "alert"]
        self.assertEqual(alerts, ["alert:harness#233:g1", "alert:harness#233:g2"])
        self.assertEqual([e["key"] for e in row["events"] if e["kind"] == "takeover"],
                         ["takeover:harness#233:g2", "takeover:harness#233:g3"])
        # Backoff for generation 1 is 30s and for generation 2 is 60s.
        decision_by_kind = [(d["kind"], d["at"]) for d in row["decisions"]]
        self.assertIn(("tick", "2026-12-25T07:11:53Z"), decision_by_kind)
        self.assertIn(("tick", "2026-12-25T07:13:23Z"), decision_by_kind)

    def test_history_replay_is_deterministic(self):
        first = lv.dumps(replay.run_history())
        second = lv.dumps(replay.run_history())
        self.assertEqual(first, second)

    def test_the_history_replay_says_it_is_not_execution(self):
        history = replay.run_history()
        self.assertIn("not_execution", history["provenance"])
        self.assertIn("not real watchdog runs", history["provenance"]["not_execution"])
        self.assertIn("real, desensitized", history["provenance"]["episodes"])
        decision = json.loads(open(os.path.join(ROOT, "results", "decision.json"),
                                   encoding="utf-8").read())
        self.assertEqual(decision["history"]["comments_only"]["takeovers"], 0)
        self.assertEqual(decision["history"]["host_checks"]["takeovers"], 16)

    def test_unnoticed_time_is_measured_from_first_claim_to_first_gone_statement(self):
        document = ha.load()
        for episode in document["episodes"]:
            first_claim = episode["claims"][0]["at"]
            first_gone = [c["at"] for c in episode["claims"] if c["gone"]][0]
            self.assertEqual(episode["unnoticed_seconds"],
                             int((lv.parse_time(first_gone)
                                  - lv.parse_time(first_claim)).total_seconds()))
            self.assertGreater(episode["unnoticed_seconds"], 0)


class ReplayResultTests(unittest.TestCase):
    def test_the_committed_results_are_what_a_fresh_run_gives(self):
        scenarios = replay.run_scenarios()
        history = replay.run_history()
        here = replay.answer_digest()
        determinism = {"digest": here, "digest_in_a_clean_process": here, "same": True}
        audit = replay.audit_outputs(scenarios, history)
        decision = replay.run_decision(scenarios, history, determinism, audit)
        results = {"synthetic": scenarios, "history": history, "decision": decision}
        self.assertEqual(replay.committed_mismatches(results), [])

    def test_a_clean_process_gives_the_same_digest(self):
        here = replay.answer_digest()
        there = replay.digest_in_a_clean_process()
        self.assertEqual(here, there)

    def test_the_replay_reports_no_leaks_and_no_parallel_writes(self):
        scenarios = replay.run_scenarios()
        history = replay.run_history()
        audit = replay.audit_outputs(scenarios, history)
        self.assertEqual(audit["leaked"], 0, audit["leaks"])
        self.assertEqual(audit["parallel_writes"], 0)

    def test_the_replay_does_not_read_the_wall_clock(self):
        source = open(os.path.join(ROOT, "liveness.py"), encoding="utf-8").read()
        tree = ast.parse(source)
        imported = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imported.extend(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom) and node.module:
                imported.append(node.module)
        self.assertEqual(sorted(set(imported)), ["__future__", "datetime", "json", "re"])
        for node in ast.walk(tree):
            if isinstance(node, ast.Attribute):
                self.assertNotIn(node.attr, ("now", "utcnow", "today", "time", "monotonic"))
        for module in ("time", "random", "socket", "urllib", "http"):
            self.assertNotIn(module, imported)

    def test_the_judge_cli_is_offline_and_writes_nothing(self):
        import tempfile
        with tempfile.TemporaryDirectory() as scratch:
            env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": scratch,
                   "HARNESS_HOME": scratch}
            out = subprocess.run(
                [sys.executable, "-B", os.path.join(ROOT, "replay.py")],
                cwd=scratch, env=env, capture_output=True, text=True, timeout=real_exec.HANG_SECONDS)
            self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
            self.assertIn("ok - scenarios=33/33", out.stdout)
            self.assertIn("ok - audit leaked=0 parallel_writes=0", out.stdout)
            self.assertEqual(os.listdir(scratch), [])


class RealExecutionTests(unittest.TestCase):
    def test_the_real_child_process_checks_pass(self):
        results = real_exec.run_all()
        self.assertEqual(len(results), 10)
        for entry in results:
            self.assertTrue(entry["ok"], (entry["name"], entry.get("detail")))
        passed = sum(1 for entry in results if entry["ok"])
        print("rec08 real_exec: %d/%d passed" % (passed, len(results)))
        self.assertEqual(passed, 10)

    def test_real_execution_is_kept_apart_from_historical_replay(self):
        # real_exec results carry no replay summary and replay carries no real pids
        results = real_exec.run_all()
        for entry in results:
            self.assertNotIn("episodes", entry)
            self.assertNotIn("takeovers", entry)
        history = replay.run_history()
        text = lv.dumps(history)
        self.assertNotIn("REAL-PROMPT-CANARY", text)
        self.assertNotIn("rec08#real", text)

    def test_every_real_check_has_a_distinct_name(self):
        names = [check.__name__ for check in real_exec.CHECKS]
        self.assertEqual(len(names), len(set(names)))


class ReplayScriptTests(unittest.TestCase):
    def test_replay_sh_prints_an_assertable_last_line(self):
        if os.environ.get("REC08_IN_REPLAY") == "1":
            # replay.sh is running this suite right now: calling it again from here would recurse.
            self.skipTest("invoked from replay.sh itself")
        output = subprocess.run(["sh", os.path.join(ROOT, "replay.sh")], cwd=os.path.dirname(ROOT),
                                capture_output=True, text=True, timeout=6 * real_exec.HANG_SECONDS,
                                env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")})
        self.assertEqual(output.returncode, 0, output.stdout + output.stderr)
        last = [line for line in output.stdout.splitlines() if line.strip()][-1]
        self.assertTrue(last.startswith("rec08-replay-ok "), last)
        for expected in ("tests=", "cases=33/33", "taken_over=16", "escalated=11",
                         "parallel_writes=0", "leaked=0", "real_child_checks=10/10",
                         "determinism=ok"):
            self.assertIn(expected, last)


def _tmpdir() -> str:
    import tempfile
    path = tempfile.mkdtemp(prefix="rec08-test-")
    return path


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
    print("rec08 tests: %d/%d passed%s" % (ran - failed, ran,
                                           (" (%d skipped)" % skipped) if skipped else ""))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
