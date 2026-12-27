#!/usr/bin/env python3
"""REC-03 (#421) tests: the five delivery stages, the recommendation, rollback, and the replay.

Run: python3 -B experiments/rec-03/tests/test_rec03.py
Standard library only; no network, no clock, no real home, nothing written outside a temp directory.
"""
from __future__ import annotations

import ast
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

import events  # noqa: E402
import replay  # noqa: E402
import stages  # noqa: E402

PROTOCOL = stages.load_protocol(ROOT / "protocol.json")
ALL = list(stages.STAGES)


def decide(source):
    stream = events.stream(source) if isinstance(source, str) else source
    return stages.replay(stream, PROTOCOL)


def reasons(decision, stage):
    return [rejection["reason"] for rejection in decision["stages"][stage]["rejections"]]


def tree(path):
    return {str(item.relative_to(path)): (hashlib.sha256(item.read_bytes()).hexdigest(),
                                          item.stat().st_mtime_ns)
            for item in sorted(Path(path).rglob("*"))
            if item.is_file() and "__pycache__" not in item.parts}


def run(*args, env=None):
    return subprocess.run([sys.executable, "-B", str(ROOT / "replay.py")] + [str(arg) for arg in args],
                          capture_output=True, text=True, stdin=subprocess.DEVNULL, env=env, cwd=str(ROOT))


class Scratch(unittest.TestCase):
    def setUp(self):
        self.scratch = Path(tempfile.mkdtemp(prefix="rec03-"))
        self.addCleanup(shutil.rmtree, self.scratch, True)


class ProtocolTest(unittest.TestCase):
    def test_the_protocol_is_pinned_and_hashed(self):
        self.assertEqual(PROTOCOL["schema"], "harness.rec03.protocol/v1")
        self.assertEqual(PROTOCOL["implementation"], stages.IMPLEMENTATION)
        self.assertEqual(tuple(PROTOCOL["stages"]), stages.STAGES)
        committed = json.loads((ROOT / "results" / "replay.json").read_text(encoding="utf-8"))
        self.assertEqual(committed["protocol_sha256"], stages.digest(PROTOCOL))
        self.assertEqual(committed["implementation"], stages.IMPLEMENTATION)

    def test_the_protocol_needs_a_scenario_and_a_fixed_clock(self):
        with tempfile.TemporaryDirectory(prefix="rec03-protocol-") as directory:
            path = Path(directory) / "protocol.json"
            good = dict(PROTOCOL)

            def load(**changes):
                path.write_text(json.dumps(dict(good, **changes)), encoding="utf-8")
                return stages.load_protocol(path)

            self.assertEqual(load()["task"], PROTOCOL["task"])
            for changes in ({"required_scenarios": []},
                            {"as_of": "2026-01-05 12:00:00"},
                            {"stages": ["implemented", "merged"]},
                            {"task": ""}):
                path.write_text(json.dumps(dict(good, **changes)), encoding="utf-8")
                if changes == {"task": ""}:
                    # An empty task is not refused by the loader; it is refused event by event.
                    self.assertEqual(stages.load_protocol(path)["task"], "")
                    continue
                with self.assertRaises(ValueError):
                    stages.load_protocol(path)
            path.write_text(json.dumps({"task": "T"}), encoding="utf-8")
            with self.assertRaises(ValueError):
                stages.load_protocol(path)

    def test_the_decision_schema_is_versioned(self):
        decision = decide("complete")
        self.assertEqual(decision["schema"], "rec03.decision/v1")
        self.assertEqual(decision["implementation"], "rec03-stages/v1")
        self.assertEqual(decision["task"], PROTOCOL["task"])
        self.assertEqual(decision["as_of"], PROTOCOL["as_of"])


class ActionKeyTest(unittest.TestCase):
    def test_the_action_key_is_a_function_of_the_content(self):
        first = events.implemented("2026-01-05T09:00:00Z")
        self.assertEqual(first["action_key"],
                         "rec03:T-rec03-demo:implemented:rec03/demo@SYNTH-COMMIT-0001")
        self.assertEqual(events.implemented("2026-01-05T09:00:00Z")["action_key"], first["action_key"])
        # The stamp is not part of the content a key is made of: the same event at another moment
        # is the same event, which is what lets a host dedup a re-delivery.
        self.assertEqual(events.implemented("2026-01-05T11:00:00Z")["action_key"], first["action_key"])
        self.assertNotEqual(events.implemented("2026-01-05T09:00:00Z", commit=events.C2)["action_key"],
                            first["action_key"])
        self.assertEqual(events.merged("2026-01-05T09:10:00Z")["action_key"],
                         "rec03:T-rec03-demo:merged:SYNTH-PR-9001")
        self.assertEqual(events.deployed("2026-01-05T09:20:00Z")["action_key"],
                         "rec03:T-rec03-demo:deployed:prod/SYNTH-COMMIT-0001")
        self.assertEqual(events.scenario("2026-01-05T09:30:00Z", "quote-200")["action_key"],
                         "rec03:T-rec03-demo:scenario_verified:quote-200@SYNTH-COMMIT-0001#1")
        self.assertEqual(events.outcome("2026-01-05T09:50:00Z")["action_key"],
                         "rec03:T-rec03-demo:outcome_credential:order_no:SYNTH-ORD-0001")
        self.assertEqual(events.rollback("2026-01-05T10:00:00Z")["action_key"],
                         "rec03:T-rec03-demo:rollback:SYNTH-RB-9001")

    def test_every_key_in_every_stream_matches_its_content(self):
        for name in events.names():
            for event in events.stream(name):
                if event["kind"] == "outcome_credential" and name == "key_mismatch":
                    continue
                self.assertEqual(event["action_key"],
                                 stages.action_key(event["task"], event["kind"], event), name)

    def test_an_event_whose_key_does_not_match_its_content_proves_nothing(self):
        decision = decide("key_mismatch")
        self.assertEqual(decision["decision"], "incomplete")
        self.assertEqual(decision["missing"], ["outcome_credential"])
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_KEY_MISMATCH])
        self.assertEqual(decision["stages"]["scenario_verified"]["status"], "proven")


class SequenceTest(unittest.TestCase):
    def test_a_gap_in_the_sequence_refuses_the_whole_stream(self):
        decision = decide("seq_gap")
        self.assertEqual(decision["decision"], "refused")
        self.assertFalse(decision["recommend_completion"])
        self.assertEqual([problem["reason"] for problem in decision["stream"]["rejections"]],
                         [stages.STREAM_MISSING_EVENT])
        self.assertIn("seq 3..3 never arrived", decision["stream"]["rejections"][0]["detail"])
        self.assertEqual(decision["stream"]["events"], 5)

    def test_a_sequence_that_runs_backwards_refuses_the_whole_stream(self):
        decision = decide("seq_reversed")
        self.assertEqual(decision["decision"], "refused")
        # Two events changed places, so the stream shows it twice over: the counter skipped 3 and
        # then went back to it, and the stamps ran backwards with it.
        self.assertEqual([problem["reason"] for problem in decision["stream"]["rejections"]],
                         [stages.STREAM_MISSING_EVENT, stages.STREAM_OUT_OF_ORDER,
                          stages.STREAM_OUT_OF_ORDER])
        self.assertEqual([problem["seq"] for problem in decision["stream"]["rejections"]], [4, 3, 3])

    def test_one_position_carrying_two_events_refuses_the_whole_stream(self):
        decision = decide("duplicate_seq")
        self.assertEqual(decision["decision"], "refused")
        self.assertEqual([problem["reason"] for problem in decision["stream"]["rejections"]],
                         [stages.STREAM_DUPLICATE_SEQ])

    def test_a_timestamp_that_runs_backwards_refuses_the_whole_stream(self):
        stream = events.numbered([events.implemented("2026-01-05T09:10:00Z"),
                                  events.merged("2026-01-05T09:00:00Z")])
        decision = decide(stream)
        self.assertEqual(decision["decision"], "refused")
        self.assertEqual([problem["reason"] for problem in decision["stream"]["rejections"]],
                         [stages.STREAM_OUT_OF_ORDER])
        self.assertIn("follows", decision["stream"]["rejections"][0]["detail"])

    def test_a_position_that_is_not_a_positive_integer_refuses_the_whole_stream(self):
        for bad in (0, -1, "3", 1.5, True, None):
            stream = [dict(event) for event in events.stream("complete")]
            stream[2]["seq"] = bad
            decision = decide(stream)
            self.assertEqual(decision["decision"], "refused", bad)
            self.assertEqual(decision["stream"]["rejections"][0]["reason"],
                             stages.STREAM_MALFORMED_SEQ, bad)
            self.assertEqual(decision["stream"]["rejections"][0]["index"], 2, bad)

    def test_a_refused_stream_says_nothing_about_any_stage(self):
        decision = decide("seq_gap")
        self.assertEqual(decision["missing"], [])
        self.assertFalse(decision["recommend_completion"])
        for name in ALL:
            self.assertEqual(decision["stages"][name]["status"], "unknown", name)
            self.assertIsNone(decision["stages"][name]["proof"], name)
        self.assertEqual([entry["outcome"] for entry in decision["audit"]], ["not_evaluated"] * 5)
        self.assertIn("被拒绝", decision["summary"])


class StageTest(unittest.TestCase):
    def test_five_proofs_recommend_completion(self):
        decision = decide("complete")
        self.assertTrue(decision["recommend_completion"])
        self.assertEqual(decision["decision"], "recommend_completion")
        self.assertEqual(decision["missing"], [])
        for name in ALL:
            self.assertEqual(decision["stages"][name]["status"], "proven", name)
            self.assertIsNotNone(decision["stages"][name]["proof"], name)
        self.assertEqual(decision["stages"]["implemented"]["proof"]["commit"], events.C1)
        self.assertEqual(decision["stages"]["merged"]["proof"]["pr"], events.PR1)
        self.assertEqual(decision["stages"]["deployed"]["proof"]["environment"], "prod")
        self.assertEqual(decision["stages"]["scenario_verified"]["proof"]["scenarios"],
                         ["quote-200", "refund-cancel"])
        self.assertEqual(decision["stages"]["outcome_credential"]["proof"]["value"], events.ORDER)
        self.assertIn("建议完成", decision["summary"])

    def test_each_stage_needs_the_one_before_it(self):
        base = events.five()
        for name in ALL[1:]:
            alone = next(event for event in base if event["kind"] == name)
            decision = decide(events.numbered([alone]))
            self.assertEqual(decision["decision"], "incomplete", name)
            self.assertEqual(reasons(decision, name), [stages.REJECT_PREREQUISITE], name)
            self.assertEqual(decision["stages"][name]["blocked_by"], stages.PREREQUISITE[name], name)
            self.assertIn(stages.PREREQUISITE[name], decision["missing"], name)

    def test_a_missing_implementation_names_all_five(self):
        decision = decide("missing_implementation")
        self.assertFalse(decision["recommend_completion"])
        self.assertEqual(decision["missing"], ALL)
        self.assertEqual(reasons(decision, "merged"), [stages.REJECT_PREREQUISITE])

    def test_a_missing_merge_names_merge_and_what_follows(self):
        decision = decide("missing_merge")
        self.assertEqual(decision["missing"], ["merged", "deployed", "scenario_verified", "outcome_credential"])
        self.assertEqual(decision["stages"]["implemented"]["status"], "proven")
        self.assertEqual(decision["stages"]["deployed"]["blocked_by"], "merged")
        self.assertEqual(reasons(decision, "deployed"), [stages.REJECT_PREREQUISITE])

    def test_a_missing_deploy_names_deploy_and_what_follows(self):
        decision = decide("missing_deploy")
        self.assertEqual(decision["missing"], ["deployed", "scenario_verified", "outcome_credential"])
        self.assertEqual(decision["stages"]["merged"]["status"], "proven")
        # Both required scenarios arrived and neither could be read: nothing was deployed.
        self.assertEqual(reasons(decision, "scenario_verified"), [stages.REJECT_PREREQUISITE] * 2)
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_PREREQUISITE])

    def test_a_missing_scenario_verification_names_it_and_the_credential(self):
        decision = decide("missing_scenario")
        self.assertEqual(decision["missing"], ["scenario_verified", "outcome_credential"])
        self.assertEqual(decision["stages"]["deployed"]["status"], "proven")
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_PREREQUISITE])

    def test_a_missing_outcome_credential_names_only_it(self):
        decision = decide("missing_outcome")
        self.assertEqual(decision["missing"], ["outcome_credential"])
        self.assertEqual(decision["stages"]["scenario_verified"]["status"], "proven")
        self.assertIsNone(decision["stages"]["outcome_credential"]["blocked_by"])
        self.assertEqual(decision["stages"]["outcome_credential"]["rejections"], [])

    def test_a_deploy_to_the_wrong_environment_proves_nothing(self):
        decision = decide("deploy_wrong_env")
        self.assertEqual(decision["missing"], ["deployed", "scenario_verified", "outcome_credential"])
        self.assertEqual(reasons(decision, "deployed"), [stages.REJECT_WRONG_ENV])

    def test_a_scenario_that_did_not_pass_proves_nothing(self):
        decision = decide("scenario_failed")
        self.assertEqual(decision["missing"], ["scenario_verified", "outcome_credential"])
        failed = [entry for entry in decision["audit"] if entry["reason"] == stages.NOTE_NOT_PASSED]
        self.assertEqual(len(failed), 1)
        self.assertEqual(failed[0]["outcome"], "accepted")
        self.assertFalse(failed[0]["proves"])
        self.assertFalse(decision["stages"]["scenario_verified"]["scenarios"]["refund-cancel"]["passed"])

    def test_one_of_two_required_scenarios_is_not_a_verification(self):
        decision = decide("partial_scenarios")
        self.assertEqual(decision["missing"], ["scenario_verified", "outcome_credential"])
        self.assertEqual([entry["reason"] for entry in decision["audit"]
                          if entry["kind"] == "scenario_verified"], [stages.NOTE_PARTIAL])
        self.assertEqual(sorted(decision["stages"]["scenario_verified"]["scenarios"]), ["quote-200"])

    def test_a_later_failed_scenario_takes_the_verification_away(self):
        decision = decide("scenario_regression")
        self.assertFalse(decision["recommend_completion"])
        self.assertEqual(decision["missing"], ["scenario_verified", "outcome_credential"])
        for name in ("scenario_verified", "outcome_credential"):
            self.assertEqual(decision["stages"][name]["status"], "unproven", name)
            self.assertEqual(decision["stages"][name]["reset"]["by"], stages.NOTE_REGRESSION, name)
        for name in ("implemented", "merged", "deployed"):
            self.assertEqual(decision["stages"][name]["status"], "proven", name)
        # The record of the run that failed is kept, beside the run that had passed.
        self.assertEqual(decision["stages"]["scenario_verified"]["scenarios"]["refund-cancel"]["run"], 2)

    def test_a_scenario_this_protocol_does_not_require_proves_nothing(self):
        stream = events.numbered([
            events.implemented(events.FIRST["implemented"]),
            events.merged(events.FIRST["merged"]),
            events.deployed(events.FIRST["deployed"]),
            events.scenario(events.FIRST["quote-200"], "smoke-only"),
        ])
        decision = decide(stream)
        self.assertEqual(reasons(decision, "scenario_verified"), [stages.REJECT_UNKNOWN_SCENARIO])
        self.assertEqual(decision["missing"], ["scenario_verified", "outcome_credential"])

    def test_a_credential_outside_the_synthetic_rule_proves_nothing(self):
        decision = decide("credential_not_synthetic")
        self.assertEqual(decision["missing"], ["outcome_credential"])
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_BAD_CREDENTIAL])

    def test_a_credential_of_an_unknown_kind_proves_nothing(self):
        stream = events.numbered(events.five()[:5] + [
            events.outcome(events.FIRST["outcome"], kind="tracking_pixel")])
        decision = decide(stream)
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_BAD_CREDENTIAL])

    def test_an_event_after_the_pinned_clock_proves_nothing(self):
        decision = decide("event_after_clock")
        self.assertEqual(decision["missing"], ["outcome_credential"])
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_AFTER_AS_OF])

    def test_an_event_of_another_task_proves_nothing(self):
        stream = [dict(event) for event in events.stream("complete")]
        stream[0] = dict(stream[0], task="T-somebody-else")
        decision = decide(stream)
        self.assertEqual(reasons(decision, "implemented"), [stages.REJECT_WRONG_TASK])
        self.assertEqual(decision["missing"], ALL)

    def test_an_event_that_cannot_be_read_proves_nothing(self):
        cases = [
            ({"kind": "implemented"}, stages.REJECT_MALFORMED),
            ({"kind": "implemented", "commit": "", "branch": "rec03/demo"}, stages.REJECT_MALFORMED),
            ({"kind": "implemented", "commit": events.C1, "branch": "rec03/demo", "at": "yesterday"},
             stages.REJECT_MALFORMED),
            ({"kind": "implemented", "commit": events.C1, "branch": "rec03/demo", "task": ""},
             stages.REJECT_MALFORMED),
            ({"kind": "scenario_verified", "scenario": "quote-200", "revision": events.C1,
              "environment": "prod", "run": 1}, stages.REJECT_MALFORMED),
            ({"kind": "scenario_verified", "scenario": "quote-200", "revision": events.C1,
              "environment": "prod", "run": 1, "passed": "yes"}, stages.REJECT_MALFORMED),
            ({"kind": "scenario_verified", "scenario": "quote-200", "revision": events.C1,
              "environment": "prod", "run": 0, "passed": True}, stages.REJECT_MALFORMED),
            ({"kind": "outcome_credential", "credential": "SYNTH-ORD-0001", "revision": events.C1,
              "environment": "prod"}, stages.REJECT_MALFORMED),
            ({"kind": "invented"}, stages.REJECT_UNKNOWN_KIND),
        ]
        for broken, reason in cases:
            stream = events.numbered([events.implemented(events.FIRST["implemented"]),
                                      dict(events.merged(events.FIRST["merged"]), **broken)])
            decision = decide(stream)
            self.assertEqual(decision["decision"], "incomplete", broken)
            self.assertFalse(decision["recommend_completion"], broken)
            said = [entry["reason"] for entry in decision["audit"] if entry["reason"]]
            self.assertEqual(said, [reason], broken)
            if broken["kind"] in ALL:
                self.assertEqual(reasons(decision, broken["kind"]), [reason], broken)


class RollbackTest(unittest.TestCase):
    def test_a_rollback_clears_all_five_stages(self):
        decision = decide("rollback_then_nothing")
        self.assertFalse(decision["recommend_completion"])
        self.assertEqual(decision["decision"], "incomplete")
        self.assertEqual(decision["missing"], ALL)
        for name in ALL:
            self.assertEqual(decision["stages"][name]["status"], "unproven", name)
            self.assertIsNone(decision["stages"][name]["proof"], name)
            self.assertEqual(decision["stages"][name]["reset"]["by"], "rollback", name)
            self.assertEqual(decision["stages"][name]["reset"]["seq"], 7, name)

    def test_a_rollback_keeps_every_event_in_the_audit_history(self):
        stream = events.stream("rollback_then_nothing")
        decision = decide("rollback_then_nothing")
        self.assertEqual(len(decision["audit"]), len(stream))
        self.assertEqual([entry["event"] for entry in decision["audit"]], stream)
        self.assertEqual([entry["seq"] for entry in decision["audit"]], [event["seq"] for event in stream])
        before = [entry for entry in decision["audit"] if entry["seq"] < 7]
        self.assertEqual([entry["outcome"] for entry in before], ["accepted"] * 6)
        self.assertEqual([entry["proves"] for entry in before], [True, True, True, False, True, True])
        self.assertEqual(decision["rollbacks"][0]["retired"], [events.C1])
        self.assertEqual(decision["audit"][-1]["reason"], stages.NOTE_ROLLBACK)

    def test_the_rolled_back_commit_cannot_be_proved_again(self):
        decision = decide("rollback_stale_reproof")
        self.assertFalse(decision["recommend_completion"])
        self.assertEqual(decision["missing"], ALL)
        self.assertEqual(reasons(decision, "implemented"), [stages.REJECT_STALE])
        self.assertIn("rolled back", decision["stages"]["implemented"]["rejections"][0]["detail"])
        self.assertEqual(reasons(decision, "merged"), [stages.REJECT_PREREQUISITE])
        self.assertEqual(reasons(decision, "scenario_verified"), [stages.REJECT_PREREQUISITE])
        self.assertEqual(reasons(decision, "outcome_credential"), [stages.REJECT_PREREQUISITE])

    def test_a_proof_about_a_superseded_commit_does_not_come_back(self):
        stream = events.numbered(events.five() + [
            events.rollback(events.FIRST["rollback"]),
            events.implemented(events.SECOND["implemented"], commit=events.C2, branch=events.BRANCH_RETRY),
            events.merged(events.SECOND["merged"], pr=events.PR2, commit=events.C2),
            events.deployed(events.SECOND["deployed"], environment="staging", revision=events.C1),
        ])
        decision = decide(stream)
        self.assertEqual(reasons(decision, "deployed"), [stages.REJECT_STALE])
        self.assertEqual(decision["missing"], ["deployed", "scenario_verified", "outcome_credential"])

    def test_a_rollback_followed_by_a_full_reproof_recommends_completion_again(self):
        stream = events.stream("rollback_then_reprove")
        decision = decide("rollback_then_reprove")
        self.assertTrue(decision["recommend_completion"])
        self.assertEqual(decision["missing"], [])
        self.assertEqual(decision["stages"]["implemented"]["proof"]["commit"], events.C2)
        self.assertEqual(decision["stages"]["outcome_credential"]["proof"]["value"], events.ORDER_2)
        self.assertEqual(len(decision["rollbacks"]), 1)
        self.assertEqual(len(decision["audit"]), len(stream))
        self.assertEqual(len(decision["audit"]), 13)
        # The first generation is still on record, proven and then cleared.
        first = [entry for entry in decision["audit"] if entry["seq"] <= 6]
        self.assertEqual([entry["outcome"] for entry in first], ["accepted"] * 6)

    def test_a_rollback_with_nothing_proven_is_still_recorded(self):
        stream = events.numbered([events.rollback("2026-01-05T09:00:00Z"),
                                  events.implemented("2026-01-05T09:10:00Z", commit=events.C1)])
        decision = decide(stream)
        self.assertEqual(decision["decision"], "incomplete")
        self.assertEqual(decision["missing"], ALL)
        self.assertEqual(len(decision["rollbacks"]), 1)
        self.assertEqual(decision["rollbacks"][0]["retired"], [events.C1])
        self.assertEqual(reasons(decision, "implemented"), [stages.REJECT_STALE])

    def test_a_new_commit_supersedes_the_proofs_of_the_one_before_it(self):
        decision = decide("new_commit_supersedes")
        self.assertEqual(decision["missing"], ["merged", "deployed", "scenario_verified", "outcome_credential"])
        self.assertEqual(decision["stages"]["implemented"]["proof"]["commit"], events.C2)
        for name in ALL[1:]:
            self.assertEqual(decision["stages"][name]["reset"]["by"], "new_commit", name)
        # What the first commit had proved is still in the history.
        self.assertEqual([entry["proves"] for entry in decision["audit"][:6]],
                         [True, True, True, False, True, True])


class ReplayTest(unittest.TestCase):
    def test_replaying_a_stream_twice_gives_the_same_bytes(self):
        for name in events.names():
            stream = events.stream(name)
            self.assertEqual(stages.render(stages.replay(stream, PROTOCOL)),
                             stages.render(stages.replay(stream, PROTOCOL)), name)

    def test_a_redelivered_event_does_not_move_the_verdict(self):
        complete = decide("complete")
        again = decide("redelivered_duplicate")
        self.assertEqual(replay.verdict(again), replay.verdict(complete))
        duplicates = [entry for entry in again["audit"] if entry["reason"] == stages.REJECT_DUPLICATE_KEY]
        self.assertEqual(len(duplicates), 1)
        self.assertEqual(duplicates[0]["seq"], 7)
        # The same holds for an event re-delivered in the middle of the stream.
        base = events.five()
        middle = events.numbered(base[:2] + [dict(base[1])] + base[2:])
        self.assertEqual(replay.verdict(decide(middle)), replay.verdict(complete))

    def test_a_duplicate_does_not_prove_a_stage_twice(self):
        base = events.five()
        twice = events.numbered(base[:3] + [dict(base[2])] + base[3:])
        decision = decide(twice)
        self.assertEqual(reasons(decision, "deployed"), [stages.REJECT_DUPLICATE_KEY])
        self.assertTrue(decision["recommend_completion"])

    def test_the_replay_does_not_read_the_wall_clock(self):
        for name in ("stages.py", "events.py", "replay.py"):
            parsed = ast.parse((ROOT / name).read_text(encoding="utf-8"))
            imported = set()
            for node in ast.walk(parsed):
                if isinstance(node, ast.Import):
                    imported.update(alias.name.split(".")[0] for alias in node.names)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    imported.add(node.module.split(".")[0])
            self.assertFalse(imported & {"time", "datetime", "calendar", "random"}, name)

    def test_the_replay_reads_nothing_and_writes_nothing(self):
        before = tree(ROOT)
        for args in ([], ["--json"], ["--list"], ["--stream", "complete"], ["--stream", "seq_gap"]):
            result = run(*args)
            self.assertEqual(result.returncode, 0, "%s: %s" % (args, result.stderr))
        self.assertEqual(before, tree(ROOT))

    def test_the_replay_gives_the_same_bytes_in_another_time_zone(self):
        def environment(zone):
            values = dict(os.environ)
            values["TZ"] = zone
            return values

        utc = run("--stream", "complete", env=environment("UTC"))
        far = run("--stream", "complete", env=environment("Pacific/Kiritimati"))
        self.assertEqual((utc.returncode, far.returncode), (0, 0))
        self.assertEqual(utc.stdout, far.stdout)
        self.assertIn("rec03.decision/v1", utc.stdout)

    def test_the_committed_results_are_what_the_replay_produces(self):
        committed = (ROOT / "results" / "replay.json").read_text(encoding="utf-8")
        self.assertEqual(committed, stages.render(replay.payload(replay.decide_all())))

    def test_every_stream_reaches_the_decision_pinned_before_the_run(self):
        self.assertEqual(set(events.EXPECTED), set(events.STREAMS))
        pinned = json.loads((ROOT / "protocol.json").read_text(encoding="utf-8"))["expected_before_running"]
        self.assertEqual(set(pinned), set(events.STREAMS))
        for name, expected in events.EXPECTED.items():
            self.assertEqual(decide(name)["decision"], expected, name)
        self.assertTrue(replay.summary(replay.decide_all())["expected_held"])

    def test_the_replay_line_is_the_one_a_reader_asserts_on(self):
        line = replay.line(replay.decide_all())
        self.assertTrue(line.startswith("rec03-replay-ok "))
        for expected in ("streams=21", "recommend=3", "incomplete=15", "refused=3",
                         "expected_held=true", "rollback_ok=true", "history_ok=true", "idempotent=true"):
            self.assertIn(expected, line)


class HostStreamTest(Scratch):
    def test_a_host_stream_is_read_as_an_array_an_object_or_lines(self):
        stream = events.stream("complete")
        self.assertEqual(stages.parse_events(json.dumps(stream)), stream)
        self.assertEqual(stages.parse_events("\n".join(json.dumps(event) for event in stream)), stream)
        self.assertEqual(stages.parse_events(json.dumps(stream[0])), [stream[0]])
        self.assertEqual(stages.parse_events(""), [])
        self.assertEqual(stages.parse_events("  \n\n"), [])
        with self.assertRaises(ValueError):
            stages.parse_events("{not json")

    def test_a_host_stream_from_a_file_replays_to_the_same_decision(self):
        path = self.scratch / "host.jsonl"
        path.write_text("\n".join(json.dumps(event) for event in events.stream("complete")),
                        encoding="utf-8")
        result = run("--events", path)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, stages.render(decide("complete")))

    def test_a_host_stream_that_lost_an_event_is_refused_from_a_file(self):
        path = self.scratch / "host.json"
        path.write_text(json.dumps(events.stream("seq_gap")), encoding="utf-8")
        result = run("--events", path)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, stages.render(decide("seq_gap")))
        self.assertIn('"decision": "refused"', result.stdout)


class PrivateDataTest(unittest.TestCase):
    def test_no_sample_carries_anything_but_synthetic_values(self):
        offenders = []
        for name in events.names():
            for event in events.stream(name):
                for field in ("commit", "revision", "pr", "id"):
                    if field in event and not event[field].startswith("SYNTH-"):
                        offenders.append((name, field, event[field]))
                if "branch" in event and not event["branch"].startswith("rec03/"):
                    offenders.append((name, "branch", event["branch"]))
                credential = event.get("credential")
                if isinstance(credential, dict) and not str(credential.get("value", "")).startswith("SYNTH-"):
                    offenders.append((name, "credential", credential.get("value")))
                self.assertEqual(event["task"], PROTOCOL["task"])
                self.assertIn(event.get("environment", "prod"), ("prod", "staging"))
        # The one exception is the counterexample that shows a non-synthetic credential proving nothing.
        self.assertEqual(offenders, [("credential_not_synthetic", "credential", "SAMPLE-NOT-SYNTH-0001")])

    def test_no_file_in_this_experiment_names_a_home_an_address_or_a_foreign_host(self):
        home = re.compile(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/")
        address = re.compile(r"[\w.+-]+@[\w-]+\.(?:com|org|net|io|cn)\b")
        host = re.compile(r"https?://([\w.-]+)")
        allowed = {"example.com", "example.org", "example.invalid"}
        problems = []
        for path in sorted(ROOT.rglob("*")):
            if not path.is_file() or "__pycache__" in path.parts:
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            relative = str(path.relative_to(ROOT))
            problems.extend("%s: a home directory path %s" % (relative, found.group(0))
                            for found in home.finditer(text))
            problems.extend("%s: an address %s" % (relative, found.group(0))
                            for found in address.finditer(text))
            problems.extend("%s: a foreign host %s" % (relative, found.group(1))
                            for found in host.finditer(text) if found.group(1) not in allowed)
        self.assertEqual(problems, [])


class Lines(unittest.TextTestResult):
    def addSuccess(self, test):
        super().addSuccess(test)
        print("ok - %s" % test.id().split(".")[-1])

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        print("skip - %s: %s" % (test.id().split(".")[-1], reason))


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(resultclass=Lines, verbosity=0).run(suite)
    bad = len({test.id().split(" ")[0] for test, _ in result.failures + result.errors})
    ran = result.testsRun - len(result.skipped)
    print("rec03 tests: %d/%d passed%s" % (
        ran - bad, ran, " (%d skipped)" % len(result.skipped) if result.skipped else ""))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
