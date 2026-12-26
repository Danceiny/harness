#!/usr/bin/env python3
"""Tests for REC-02 (#420): the read-only detector of rechecks that bring no new evidence.

Run: python3 -B experiments/rec-02/tests/test_rec02.py
Prints `ok - <name>` lines and a final `rec02 tests: N/N passed` summary.
Standard library only; no wall clock, no network, no model calls, never the real home.
"""
import ast
import copy
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))

import decide  # noqa: E402
import extract_real  # noqa: E402

PYTHON = sys.executable or "python3"
DECIDE = str(ROOT / "decide.py")
EXTRACT = str(ROOT / "extract_real.py")
SAMPLES = ROOT / "samples"
COUNTEREXAMPLES = json.loads((ROOT / "counterexamples.json").read_text(encoding="utf-8"))
SCHEMA = json.loads((ROOT / "schema.json").read_text(encoding="utf-8"))


def dig(pair, times=32, prefix="sha256:"):
    return prefix + pair * times


A = dig("1a")
B = dig("2b")
C = dig("3c")
SHORT = "abcdef0123456789"          # 16 hex digits, no algorithm named
NAMED = dig("70", 20, "sha1:")      # 40 hex digits, named


def rd(gap, number, at, evidence):
    return {"gap": gap, "round": number, "at": at, "evidence": list(evidence)}


def hints_of(decision):
    return [[hint["gap"], hint["rounds"][0], hint["rounds"][1]] for hint in decision["hints"]]


def verdicts_of(decision):
    return {row["gap"]: row["verdict"] for row in decision["gaps"]}


def row_of(decision, gap):
    for row in decision["gaps"]:
        if row["gap"] == gap:
            return row
    raise AssertionError("no gap %r in the decision" % (gap,))


def refuse(rounds):
    """The refusal `decide` raises for a stream, as a document."""
    try:
        decide.decide(rounds)
    except decide.Refusal as refusal:
        return refusal.document()
    raise AssertionError("the stream was decided, not refused")


def run_cli(args, stdin=None, env=None, cwd=None):
    environment = dict(os.environ)
    environment.update(env or {})
    return subprocess.run([PYTHON, "-B", DECIDE] + list(args), input=stdin, text=True,
                          capture_output=True, env=environment, cwd=cwd)


def tree(directory):
    """Every file under `directory`: its relative path, bytes and modification time."""
    found = {}
    for path in sorted(Path(directory).rglob("*")):
        if path.is_file():
            found[str(path.relative_to(directory))] = (
                path.read_bytes(), path.stat().st_mtime_ns)
    return found


class TheRule(unittest.TestCase):
    def test_two_rounds_with_the_same_evidence_ask_for_a_change_of_strategy(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A, B]),
            rd("g", 2, "2026-12-20T11:00:00Z", [B, A]),
        ])
        self.assertEqual(decision["schema"], decide.SCHEMA_DECISION)
        self.assertEqual(decision["rule"], decide.RULE)
        self.assertTrue(decision["read_only"])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(verdicts_of(decision), {"g": decide.ACTION})
        hint = decision["hints"][0]
        self.assertEqual(hint["action"], "change_strategy")
        self.assertEqual(hint["rounds"], [1, 2])
        self.assertEqual(hint["at"], ["2026-12-20T10:00:00.000000000Z",
                                      "2026-12-20T11:00:00.000000000Z"])
        self.assertEqual(hint["evidence_count"], 2)
        self.assertEqual(hint["rounds_without_new_evidence"], 1)
        # The hint says which gap, which two rounds, and what to do about it.
        self.assertIn("g", hint["message"])
        self.assertIn("第 1 轮与第 2 轮", hint["message"])
        self.assertIn("改变策略", hint["message"])
        row = row_of(decision, "g")
        self.assertEqual(row["trigger"], hint)
        self.assertEqual(row["last_new_evidence_round"], 1)
        self.assertEqual(row["rounds_without_new_evidence"], 1)
        self.assertEqual([step["added"] for step in row["trail"]], [2, 0])

    def test_a_single_round_is_never_a_pair(self):
        decision = decide.decide([rd("g", 1, "2026-12-20T10:00:00Z", [A])])
        self.assertEqual(decision["hints"], [])
        self.assertEqual(verdicts_of(decision), {"g": decide.CONTINUE})
        self.assertEqual(row_of(decision, "g")["rounds_without_new_evidence"], 0)
        self.assertEqual(decision["rounds"], 1)

    def test_an_empty_stream_decides_nothing(self):
        decision = decide.decide([])
        self.assertEqual(decision["gaps"], [])
        self.assertEqual(decision["hints"], [])
        self.assertEqual(decision["rounds"], 0)
        self.assertIsNone(decision["evaluated_at"])

    def test_new_evidence_resets_the_count_from_that_round(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A, B]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(verdicts_of(decision), {"g": decide.CONTINUE})
        row = row_of(decision, "g")
        self.assertEqual(row["last_new_evidence_round"], 3)
        self.assertEqual(row["rounds_without_new_evidence"], 0)
        self.assertIsNone(row["trigger"])
        self.assertEqual([step["added"] for step in row["trail"]], [1, 0, 1])

    def test_every_repeated_pair_is_hinted_and_the_count_grows(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A]),
            rd("g", 4, "2026-12-20T13:00:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2], ["g", 2, 3], ["g", 3, 4]])
        self.assertEqual([hint["rounds_without_new_evidence"] for hint in decision["hints"]],
                         [1, 2, 3])
        row = row_of(decision, "g")
        self.assertEqual(row["rounds_without_new_evidence"], 3)
        self.assertEqual(row["last_new_evidence_round"], 1)
        self.assertEqual(row["trigger"], decision["hints"][-1])

    def test_a_later_round_that_cites_fewer_digests_adds_nothing(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A, B, C]),
            rd("g", 2, "2026-12-20T11:00:00Z", [B]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(decision["hints"][0]["evidence_count"], 1)

    def test_a_round_that_cites_nothing_twice_is_a_pair(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", []),
            rd("g", 2, "2026-12-20T11:00:00Z", []),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(decision["hints"][0]["evidence_count"], 0)

    def test_the_first_round_is_the_baseline_however_little_it_cites(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", []),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["g", 2, 3]])
        self.assertEqual(row_of(decision, "g")["last_new_evidence_round"], 2)

    def test_evidence_resurrected_from_an_earlier_round_is_new_against_its_predecessor(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [B]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A, B]),
        ])
        self.assertEqual(decision["hints"], [])
        self.assertEqual(row_of(decision, "g")["last_new_evidence_round"], 3)

    def test_cumulative_sets_make_a_resurrected_digest_old(self):
        # The host chooses the semantics: with the union so far as each round's set, a digest
        # that was cited before is not new again.
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A, B]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A, B]),
        ])
        self.assertEqual(hints_of(decision), [["g", 2, 3]])

    def test_round_numbers_need_only_increase(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 7, "2026-12-20T11:00:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 7]])
        self.assertEqual(row_of(decision, "g")["first_round"], 1)
        self.assertEqual(row_of(decision, "g")["last_round"], 7)

    def test_gaps_are_compared_apart(self):
        decision = decide.decide([
            rd("a", 1, "2026-12-20T10:00:00Z", [A]),
            rd("b", 1, "2026-12-20T10:30:00Z", [B]),
            rd("a", 2, "2026-12-20T11:00:00Z", [A]),
            rd("b", 2, "2026-12-20T11:30:00Z", [B, C]),
        ])
        self.assertEqual(hints_of(decision), [["a", 1, 2]])
        self.assertEqual(verdicts_of(decision), {"a": decide.ACTION, "b": decide.CONTINUE})
        self.assertEqual([row["gap"] for row in decision["gaps"]], ["a", "b"])

    def test_hints_come_in_the_order_the_rounds_did(self):
        decision = decide.decide([
            rd("b", 1, "2026-12-20T10:00:00Z", [A]),
            rd("b", 2, "2026-12-20T10:30:00Z", [A]),
            rd("a", 1, "2026-12-20T11:00:00Z", [A]),
            rd("a", 2, "2026-12-20T11:30:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["b", 1, 2], ["a", 1, 2]])
        self.assertEqual([row["gap"] for row in decision["gaps"]], ["a", "b"])

    def test_evidence_is_a_set(self):
        # Order, repeats, case and surrounding blanks do not make another set.
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A, B]),
            rd("g", 2, "2026-12-20T11:00:00Z", [" " + B.upper() + " ", A, A, B]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(decision["hints"][0]["evidence_count"], 2)
        self.assertEqual(row_of(decision, "g")["trail"][0]["evidence_digest"],
                         row_of(decision, "g")["trail"][1]["evidence_digest"])

    def test_short_and_named_digests_are_digests(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [SHORT, NAMED]),
            rd("g", 2, "2026-12-20T11:00:00Z", [NAMED, SHORT]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])


class Idempotence(unittest.TestCase):
    def test_a_delivered_again_round_is_not_a_round(self):
        rounds = [
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
        ]
        again = rounds + [rounds[1], rounds[1], rounds[0]]
        decision = decide.decide(again)
        self.assertEqual(decision["rounds"], 2)
        self.assertEqual(decision["duplicates"], 3)
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        row = row_of(decision, "g")
        self.assertEqual(row["rounds"], 2)
        self.assertEqual(row["duplicates"], 3)
        self.assertEqual(row["rounds_without_new_evidence"], 1)
        self.assertEqual(len(row["trail"]), 2)

    def test_a_duplicate_after_later_rounds_changes_nothing(self):
        rounds = [
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A, B]),
        ]
        plain = decide.decide(rounds)
        late = decide.decide(rounds + [rounds[1]])
        self.assertEqual(late["hints"], plain["hints"])
        self.assertEqual(late["input_digest"], plain["input_digest"])
        self.assertEqual(late["rounds"], plain["rounds"])
        self.assertEqual(late["duplicates"], 1)
        before, after = row_of(plain, "g"), row_of(late, "g")
        self.assertEqual(after["duplicates"], 1)
        self.assertEqual({key: value for key, value in after.items() if key != "duplicates"},
                         {key: value for key, value in before.items() if key != "duplicates"})

    def test_a_duplicate_is_the_same_event_however_its_evidence_is_written(self):
        rounds = [
            rd("g", 1, "2026-12-20T10:00:00Z", [A, B]),
            rd("g", 2, "2026-12-20T11:00:00Z", [B, A]),
            rd("g", 2, "2026-12-20T11:00:00.000Z", [A, B, A]),
        ]
        decision = decide.decide(rounds)
        self.assertEqual(decision["rounds"], 2)
        self.assertEqual(decision["duplicates"], 1)

    def test_a_round_redelivered_with_other_content_is_refused(self):
        refusal = refuse([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A, B]),
        ])
        self.assertEqual(refusal["reason"], "conflict")
        self.assertEqual(refusal["gap"], "g")
        self.assertEqual(refusal["round"], 2)
        self.assertEqual(refusal["record"], 2)
        self.assertEqual(refusal["schema"], decide.SCHEMA_REFUSAL)

    def test_a_round_redelivered_at_another_instant_is_refused(self):
        refusal = refuse([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 1, "2026-12-20T10:00:01Z", [A]),
        ])
        self.assertEqual(refusal["reason"], "conflict")


class Refusals(unittest.TestCase):
    def test_a_round_out_of_order_is_refused(self):
        refusal = refuse([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 3, "2026-12-20T12:00:00Z", [A, B]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
        ])
        self.assertEqual(refusal["reason"], "out-of-order")
        self.assertEqual(refusal["order"], "round")
        self.assertEqual(refusal["round"], 2)
        self.assertEqual(refusal["record"], 2)

    def test_a_round_dated_before_its_predecessor_is_refused(self):
        refusal = refuse([
            rd("g", 1, "2026-12-20T11:00:00Z", [A]),
            rd("g", 2, "2026-12-20T10:00:00Z", [A]),
        ])
        self.assertEqual(refusal["reason"], "out-of-order")
        self.assertEqual(refusal["order"], "time")

    def test_two_rounds_at_the_same_instant_are_in_order(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T10:00:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])

    def test_one_gap_out_of_order_refuses_the_whole_stream(self):
        # The other gap is sound; nothing is decided for it either.
        refusal = refuse([
            rd("a", 1, "2026-12-20T10:00:00Z", [A]),
            rd("b", 1, "2026-12-20T10:00:00Z", [A]),
            rd("b", 2, "2026-12-20T11:00:00Z", [A]),
            rd("a", 2, "2026-12-20T09:00:00Z", [A]),
        ])
        self.assertEqual(refusal["reason"], "out-of-order")
        self.assertEqual(refusal["gap"], "a")

    def test_fresh_ids_paths_and_free_text_are_not_digests(self):
        for entry in ["E-20261220-aaf99a", "/var/log/verify.log", "make verify", "", "sha256:",
                      "sha256:" + "z" * 64, "1a" * 7, "0x" + "1a" * 32, 17, None, ["a"]]:
            with self.subTest(entry=entry):
                refusal = refuse([
                    rd("g", 1, "2026-12-20T10:00:00Z", [entry]),
                    rd("g", 2, "2026-12-20T11:00:00Z", [entry]),
                ])
                self.assertEqual(refusal["reason"], "bad-evidence")

    def test_a_rejected_evidence_entry_is_not_echoed(self):
        # A path, a command or anything else a host passed by mistake stays out of the refusal:
        # where it was and how long it was is enough to find it.
        secret = "/opt/private/logs/make verify output.txt"
        refusal = refuse([rd("g", 1, "2026-12-20T10:00:00Z", [A, secret])])
        self.assertEqual(refusal["reason"], "bad-evidence")
        self.assertNotIn(secret, json.dumps(refusal))
        self.assertIn("entry 2", refusal["detail"])
        self.assertIn(str(len(secret)), refusal["detail"])

    def test_a_malformed_record_is_refused(self):
        good = rd("g", 1, "2026-12-20T10:00:00Z", [A])
        broken = [
            ("missing-field", {key: value for key, value in good.items() if key != "at"}),
            ("missing-field", {key: value for key, value in good.items() if key != "evidence"}),
            ("missing-field", {key: value for key, value in good.items() if key != "gap"}),
            ("missing-field", {key: value for key, value in good.items() if key != "round"}),
            ("bad-round", dict(good, round=0)),
            ("bad-round", dict(good, round=-1)),
            ("bad-round", dict(good, round=1.0)),
            ("bad-round", dict(good, round="1")),
            ("bad-round", dict(good, round=True)),
            ("bad-round", dict(good, round=None)),
            ("bad-timestamp", dict(good, at="2026-12-20T10:00:00")),
            ("bad-timestamp", dict(good, at="2026-12-20T10:00:00+01:00")),
            ("bad-timestamp", dict(good, at="2026-12-20 10:00:00Z")),
            ("bad-timestamp", dict(good, at="2026-02-30T10:00:00Z")),
            ("bad-timestamp", dict(good, at="2026-13-01T10:00:00Z")),
            ("bad-timestamp", dict(good, at="2026-12-20T24:00:00Z")),
            ("bad-timestamp", dict(good, at="2026-12-20T10:00:61Z")),
            ("bad-timestamp", dict(good, at="2026-12-20T10:00:00.1234567890Z")),
            ("bad-timestamp", dict(good, at=1763623200)),
            ("bad-gap", dict(good, gap="")),
            ("bad-gap", dict(good, gap=" g ")),
            ("bad-gap", dict(good, gap="g\n")),
            ("bad-gap", dict(good, gap=7)),
            ("bad-gap", dict(good, gap="x" * 201)),
            ("bad-evidence", dict(good, evidence="sha256:" + "1a" * 32)),
            ("bad-evidence", dict(good, evidence=None)),
            ("not-an-object", "round 1"),
            ("not-an-object", None),
            ("not-an-object", [good]),
        ]
        for reason, record in broken:
            with self.subTest(record=record):
                self.assertEqual(refuse([record])["reason"], reason)

    def test_a_leap_day_is_a_day_and_a_leap_second_is_a_second(self):
        decision = decide.decide([
            rd("g", 1, "2024-02-29T23:59:60Z", [A]),
            rd("g", 2, "2024-03-01T00:00:00Z", [A]),
        ])
        self.assertEqual(hints_of(decision), [["g", 1, 2]])
        self.assertEqual(refuse([rd("g", 1, "2026-02-29T00:00:00Z", [A])])["reason"],
                         "bad-timestamp")

    def test_instants_are_normalized_and_compared_as_instants(self):
        self.assertEqual(decide.instant("2026-12-20T10:55:35Z"),
                         decide.instant("2026-12-20T10:55:35.000Z"))
        self.assertEqual(decide.instant("2026-12-20T10:55:35.5Z"),
                         "2026-12-20T10:55:35.500000000Z")
        self.assertLess(decide.instant("2026-12-20T10:55:35Z"),
                        decide.instant("2026-12-20T10:55:35.000000001Z"))
        self.assertLess(decide.instant("2026-12-20T23:59:59Z"),
                        decide.instant("2026-12-21T00:00:00Z"))


class InputForms(unittest.TestCase):
    def test_an_array_a_record_an_envelope_and_lines_all_load(self):
        one = rd("g", 1, "2026-12-20T10:00:00Z", [A])
        two = rd("g", 2, "2026-12-20T11:00:00Z", [A])
        as_array = decide.load_rounds(json.dumps([one, two]))
        as_lines = decide.load_rounds(json.dumps(one) + "\n\n" + json.dumps(two) + "\n")
        as_envelope = decide.load_rounds(json.dumps(
            {"schema": decide.SCHEMA_ROUNDS, "note": "x", "rounds": [one, two]}))
        as_record = decide.load_rounds(json.dumps(one))
        self.assertEqual(as_array, [one, two])
        self.assertEqual(as_lines, [one, two])
        self.assertEqual(as_envelope, [one, two])
        self.assertEqual(as_record, [one])
        self.assertEqual(decide.load_rounds(""), [])
        self.assertEqual(decide.load_rounds("  \n"), [])

    def test_an_unknown_or_missing_schema_is_refused(self):
        one = rd("g", 1, "2026-12-20T10:00:00Z", [A])
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds(json.dumps({"schema": "harness.rec02.rounds/v2", "rounds": [one]}))
        self.assertEqual(caught.exception.reason, "schema")
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds(json.dumps({"schema": decide.SCHEMA_ROUNDS}))
        self.assertEqual(caught.exception.reason, "bad-rounds")
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds(json.dumps({"schema": decide.SCHEMA_ROUNDS, "rounds": one}))
        self.assertEqual(caught.exception.reason, "bad-rounds")

    def test_a_line_that_is_not_a_round_record_is_refused(self):
        one = rd("g", 1, "2026-12-20T10:00:00Z", [A])
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds(json.dumps(one) + "\n{not json}\n")
        self.assertEqual(caught.exception.reason, "not-json")
        self.assertEqual(caught.exception.record, 2)
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds(json.dumps(one) + "\n" + json.dumps(
                {"schema": decide.SCHEMA_ROUNDS, "rounds": [one]}))
        self.assertEqual(caught.exception.reason, "not-an-object")
        with self.assertRaises(decide.Refusal) as caught:
            decide.load_rounds("42")
        self.assertEqual(caught.exception.reason, "not-an-object")


class ReadOnlyAndFixedClock(unittest.TestCase):
    def test_the_core_imports_nothing_that_reads_a_clock_or_writes(self):
        allowed = {"__future__", "argparse", "hashlib", "json", "re", "sys"}
        for module, expected in [
            (decide, allowed),
            (extract_real, {"__future__", "argparse", "hashlib", "json", "re", "sys", "decide"}),
        ]:
            tree = ast.parse(Path(module.__file__).read_text(encoding="utf-8"))
            imported = set()
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    imported.update(alias.name.split(".")[0] for alias in node.names)
                elif isinstance(node, ast.ImportFrom):
                    imported.add((node.module or "").split(".")[0])
            self.assertEqual(imported, expected, module.__name__)
            for node in ast.walk(tree):
                if not isinstance(node, ast.Call):
                    continue
                called = node.func
                if isinstance(called, ast.Name) and called.id == "open":
                    modes = node.args[1:] + [word.value for word in node.keywords
                                             if word.arg == "mode"]
                    for mode in modes:
                        self.assertEqual(ast.literal_eval(mode), "r")
                if isinstance(called, ast.Attribute):
                    self.assertNotIn(called.attr, {
                        "write", "write_text", "write_bytes", "writelines", "remove", "unlink",
                        "replace", "rename", "mkdir", "makedirs", "rmdir", "chmod", "system",
                        "popen", "run", "check_output", "copy", "copytree", "move", "touch",
                    }, "%s calls .%s" % (module.__name__, called.attr))

    def test_the_input_is_not_changed(self):
        # Unsorted on purpose: a core that normalized or sorted the caller's records in place
        # would leave a trace here.
        rounds = [
            rd("g", 1, "2026-12-20T10:00:00Z", [B, A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [C, B]),
            rd("g", 2, "2026-12-20T11:00:00Z", [B, C]),
        ]
        before = copy.deepcopy(rounds)
        decide.decide(rounds)
        self.assertEqual(rounds, before)

    def test_the_decision_is_dated_by_the_fixed_clock(self):
        rounds = [
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
        ]
        self.assertEqual(decide.decide(rounds)["evaluated_at"], "2026-12-20T11:00:00.000000000Z")
        self.assertEqual(decide.decide(rounds, now="2026-12-26T00:00:00Z")["evaluated_at"],
                         "2026-12-26T00:00:00.000000000Z")
        with self.assertRaises(ValueError):
            decide.decide(rounds, now="yesterday")

    def test_the_same_stream_decides_the_same_bytes_whatever_the_timezone(self):
        sample = str(SAMPLES / "real-harness-history.json")
        first = run_cli([sample])
        self.assertEqual(first.returncode, 0, first.stderr)
        again = run_cli([sample])
        self.assertEqual(again.stdout, first.stdout)
        for zone in ["UTC", "Asia/Shanghai", "America/New_York"]:
            other = run_cli([sample, "--now", "2026-12-26T00:00:00Z"], env={"TZ": zone})
            self.assertEqual(other.returncode, 0, other.stderr)
            self.assertEqual(other.stdout, run_cli(
                [sample, "--now", "2026-12-26T00:00:00Z"], env={"TZ": "UTC"}).stdout)
        self.assertIn('"evaluated_at": "2026-12-26T00:00:00.000000000Z"', other.stdout)

    def test_the_input_digest_binds_the_decision_to_its_stream(self):
        rounds = [rd("g", 1, "2026-12-20T10:00:00Z", [A])]
        self.assertEqual(decide.decide(rounds)["input_digest"],
                         decide.decide(rounds + [rounds[0]])["input_digest"])
        self.assertNotEqual(decide.decide(rounds)["input_digest"],
                            decide.decide([rd("g", 1, "2026-12-20T10:00:00Z", [B])])["input_digest"])
        self.assertNotEqual(decide.decide(rounds)["input_digest"],
                            decide.decide([rd("h", 1, "2026-12-20T10:00:00Z", [A])])["input_digest"])
        self.assertTrue(decide.decide(rounds)["input_digest"].startswith("sha256:"))

    def test_the_command_line_writes_nothing(self):
        with tempfile.TemporaryDirectory() as scratch:
            home = Path(scratch) / "harness-home"
            work = Path(scratch) / "work"
            home.mkdir()
            work.mkdir()
            (home / "engineer.toml").write_text("name = 'x'\n", encoding="utf-8")
            (work / "keep.txt").write_text("keep\n", encoding="utf-8")
            before = tree(scratch)
            runs = [
                (["--text"], json.dumps(rd("g", 1, "2026-12-20T10:00:00Z", [A]))),
                ([str(SAMPLES / "two-rounds-same-evidence.json")], None),
                ([str(SAMPLES / "duplicate-delivery.jsonl")], None),
                ([str(SAMPLES / "out-of-order.json")], None),
                (["--now", "2026-12-26T00:00:00Z"], json.dumps(
                    rd("g", 1, "2026-12-20T10:00:00Z", [A]))),
            ]
            for args, stdin in runs:
                done = run_cli(args, stdin=stdin, cwd=str(work), env={"HARNESS_HOME": str(home)})
                self.assertIn(done.returncode, (0, 2), done.stderr)
            self.assertEqual(tree(scratch), before)
            self.assertEqual(sorted(path.name for path in work.iterdir()), ["keep.txt"])

    def test_the_refusal_is_machine_readable_and_the_exit_code_is_two(self):
        done = run_cli([str(SAMPLES / "out-of-order.json")])
        self.assertEqual(done.returncode, 2)
        refusal = json.loads(done.stdout)
        self.assertEqual(refusal["schema"], decide.SCHEMA_REFUSAL)
        self.assertEqual(refusal["reason"], "out-of-order")
        self.assertEqual(refusal["order"], "round")
        self.assertTrue(refusal["read_only"])
        self.assertIn("out-of-order", done.stderr)
        self.assertNotIn("gap-demo-out-of-order：", done.stdout)   # no decision was printed

    def test_the_text_form_names_the_gap_the_rounds_and_the_way_out(self):
        done = run_cli(["--text", str(SAMPLES / "two-rounds-same-evidence.json")])
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("gap-demo-same-evidence", done.stdout)
        self.assertIn("改变策略", done.stdout)
        self.assertIn("第 1 轮", done.stdout)
        self.assertIn("第 2 轮", done.stdout)
        quiet = run_cli(["--text"], stdin=json.dumps(rd("g", 1, "2026-12-20T10:00:00Z", [A])))
        self.assertIn("继续", quiet.stdout)

    def test_the_replay_script_writes_nothing_and_ends_in_one_line(self):
        script = (ROOT / "replay.sh").read_text(encoding="utf-8")
        for line in script.splitlines():
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            for noise in ["2>&1", ">&2", "2>/dev/null"]:
                stripped = stripped.replace(noise, " ")
            for token in [">", "tee ", "cp ", "mv ", "rm ", "mkdir", "touch", "sed -i",
                          "mktemp", "install "]:
                self.assertNotIn(token, stripped, "replay.sh: %r" % stripped)
        self.assertIn("rec02-replay-ok", script)


class TheSamples(unittest.TestCase):
    def test_every_sample_decides_as_its_counterexample_says(self):
        cases = COUNTEREXAMPLES["cases"]
        self.assertEqual(len(cases), 14)
        seen = set()
        for case in cases:
            with self.subTest(case=case["id"]):
                self.assertNotIn(case["id"], seen)
                seen.add(case["id"])
                self.assertTrue(case["naive"] and case["rec02"])
                path = ROOT / case["sample"]
                self.assertTrue(path.is_file(), case["sample"])
                expect = case["expect"]
                try:
                    decision = decide.decide(decide.load_rounds(path.read_text(encoding="utf-8")))
                except decide.Refusal as refusal:
                    self.assertEqual(expect["outcome"], "refused", case["sample"])
                    self.assertEqual(refusal.reason, expect["reason"])
                    self.assertEqual(refusal.order, expect.get("order"))
                    continue
                self.assertEqual(expect["outcome"], "decided", case["sample"])
                self.assertEqual(decision["rounds"], expect["rounds"])
                self.assertEqual(decision["duplicates"], expect["duplicates"])
                self.assertEqual(hints_of(decision), expect["hints"])
                self.assertEqual(verdicts_of(decision), expect["verdicts"])
                for gap, number in expect.get("last_new_evidence_round", {}).items():
                    self.assertEqual(row_of(decision, gap)["last_new_evidence_round"], number)
                for gap, number in expect.get("rounds_without_new_evidence", {}).items():
                    self.assertEqual(row_of(decision, gap)["rounds_without_new_evidence"], number)

    def test_every_synthetic_sample_is_accounted_for(self):
        listed = {case["sample"] for case in COUNTEREXAMPLES["cases"]}
        on_disk = {"samples/" + path.name for path in SAMPLES.iterdir()
                   if path.name != "real-harness-history.json"}
        self.assertEqual(listed, on_disk)

    def test_every_hint_of_every_sample_names_its_gap_and_two_adjacent_rounds(self):
        for path in sorted(SAMPLES.iterdir()):
            with self.subTest(sample=path.name):
                try:
                    decision = decide.decide(decide.load_rounds(path.read_text(encoding="utf-8")))
                except decide.Refusal:
                    continue
                for row in decision["gaps"]:
                    numbers = [step["round"] for step in row["trail"]]
                    self.assertEqual(numbers, sorted(set(numbers)))
                for hint in decision["hints"]:
                    self.assertEqual(hint["action"], "change_strategy")
                    self.assertIn(hint["gap"], hint["message"])
                    self.assertIn("第 %d 轮与第 %d 轮" % tuple(hint["rounds"]), hint["message"])
                    self.assertIn("改变策略", hint["message"])
                    row = row_of(decision, hint["gap"])
                    at = [step["round"] for step in row["trail"]]
                    first, second = at.index(hint["rounds"][0]), at.index(hint["rounds"][1])
                    self.assertEqual(second, first + 1)


class TheRealHistory(unittest.TestCase):
    def setUp(self):
        self.path = SAMPLES / "real-harness-history.json"
        self.text = self.path.read_text(encoding="utf-8")
        self.document = json.loads(self.text)
        self.decision = decide.decide(decide.load_rounds(self.text))

    def test_the_sample_carries_no_private_data(self):
        for pattern, what in [
            (r"/Users/|/home/", "a home directory"),
            (r"(?<![\w.])/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+", "a path"),
            (r"\bT-[A-Za-z0-9]", "a task id"),
            (r"\bE-\d{8}-", "an evidence id"),
            (r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", "a session id"),
            (r"\bmake\b|\bcargo\b|\bgit\b|\bsh -c\b", "a command"),
            (r"@", "an address"),
        ]:
            found = re.search(pattern, self.text)
            if found is not None:
                self.fail("the real sample carries %s: %r" % (what, found.group(0)))

    def test_the_sample_holds_only_pseudonyms_round_numbers_instants_and_digests(self):
        self.assertEqual(set(self.document), {"schema", "provenance", "rounds"})
        self.assertEqual(self.document["schema"], decide.SCHEMA_ROUNDS)
        provenance = self.document["provenance"]
        self.assertEqual(set(provenance),
                         {"kind", "desensitized", "derivation", "until", "rules", "counts",
                          "gap_items"})
        self.assertEqual(provenance["kind"], "real-history")
        self.assertTrue(provenance["desensitized"])
        self.assertEqual(provenance["derivation"], extract_real.DERIVATION)
        # The sample is the history up to its own last round, so reading the journal later
        # derives the same bytes.
        self.assertEqual(provenance["until"], "2026-12-26T14:10:57.000000000Z")
        self.assertEqual(provenance["until"], self.decision["evaluated_at"])
        for record in self.document["rounds"]:
            self.assertEqual(set(record), {"gap", "round", "at", "evidence"})
            self.assertRegex(record["gap"], r"^gap-[0-9a-f]{12}$")
            self.assertRegex(decide.instant(record["at"]), r"^\d{4}-\d{2}-\d{2}T")
            for entry in record["evidence"]:
                self.assertRegex(entry, decide._DIGEST.pattern)
        # The words beside the numbers are the derivation's own, and nothing from the stream.
        self.assertEqual(provenance["rules"], extract_real.rules())
        # Each gap's acceptance item is one of the items this history names, nothing else.
        gaps = {record["gap"] for record in self.document["rounds"]}
        self.assertEqual(set(provenance["gap_items"]), gaps)
        self.assertEqual(sorted(set(provenance["gap_items"].values())), [
            "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "approvals", "committed", "contract",
            "handoff", "inbox", "pushed", "reviewed", "rule-M-820", "rule-M-872", "rule-M-873",
            "rule-M-874", "tested", "verify"])

    def test_the_sample_replays_to_the_recorded_measurement(self):
        decision = self.decision
        self.assertEqual(decision["rounds"], 218)
        self.assertEqual(len(decision["gaps"]), 105)
        pairs = sum(max(row["rounds"] - 1, 0) for row in decision["gaps"])
        self.assertEqual(pairs, 113)
        self.assertEqual(len(decision["hints"]), 97)
        self.assertEqual(sum(1 for row in decision["gaps"]
                             if row["verdict"] == "change_strategy"), 36)
        self.assertEqual(decision["evaluated_at"], "2026-12-26T14:10:57.000000000Z")
        counts = provenance_counts(self.document)
        self.assertEqual(counts["rounds"], 218)
        self.assertEqual(counts["gaps"], 105)
        # Every pair that had an evidence record in between brought new evidence: all 97 pairs
        # without new evidence recorded nothing at all between their two rounds.
        self.assertEqual(counts["pairs_with_a_record_between"], 16)
        self.assertEqual(counts["pairs_with_a_record_between"] + len(decision["hints"]), pairs)
        # Every hint is a pair in which the later round added nothing.
        for hint in decision["hints"]:
            row = row_of(decision, hint["gap"])
            step = [item for item in row["trail"] if item["round"] == hint["rounds"][1]][0]
            self.assertEqual(step["added"], 0)

    def test_the_pairs_without_new_evidence_are_counted_by_acceptance_item(self):
        items = self.document["provenance"]["gap_items"]
        pairs, without = {}, {}
        for row in self.decision["gaps"]:
            item = items[row["gap"]]
            pairs[item] = pairs.get(item, 0) + max(row["rounds"] - 1, 0)
            without[item] = without.get(item, 0) + sum(
                1 for hint in self.decision["hints"] if hint["gap"] == row["gap"])
        self.assertEqual(sum(pairs.values()), 113)
        self.assertEqual(sum(without.values()), 97)
        for item, pair_count, without_count in [
            ("approvals", 24, 23), ("contract", 24, 23), ("verify", 12, 9), ("D1", 11, 8),
            ("handoff", 9, 8), ("rule-M-874", 5, 5), ("D2", 8, 4), ("D3", 6, 4),
            ("reviewed", 4, 4), ("tested", 4, 4), ("rule-M-820", 3, 3), ("committed", 1, 1),
            ("inbox", 1, 1), ("pushed", 1, 0),
        ]:
            self.assertEqual((pairs[item], without[item]), (pair_count, without_count), item)
        # The two items that record no evidence of their own carry half of all pairs without
        # new evidence; an item that runs a command (`verify`) is repeated less often.
        self.assertEqual(without["approvals"] + without["contract"], 46)

    def test_the_real_sample_is_one_stream_per_gap_in_order(self):
        last = {}
        for record in self.document["rounds"]:
            gap, number, at = record["gap"], record["round"], record["at"]
            if gap in last:
                self.assertGreater(number, last[gap][0])
                self.assertGreaterEqual(at, last[gap][1])
            last[gap] = (number, at)


def provenance_counts(document):
    return document["provenance"]["counts"]


class TheExtractor(unittest.TestCase):
    TASK = "T-demo-secret-title"

    def stream(self):
        journal = [
            {"ts": "2026-12-20T09:00:00Z", "kind": "evidence", "project": "demo", "id": "E-1",
             "task": self.TASK, "label": "verify", "exit_code": 2, "duration_s": 12.5},
            {"ts": "2026-12-20T09:05:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["verify", "D1"]},
            # the same event written twice
            {"ts": "2026-12-20T09:05:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["D1", "verify"]},
            # another check in the same second: for `verify` and `D1` it is a second round at
            # the same instant, which cannot be told from a redelivery
            {"ts": "2026-12-20T09:05:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["verify", "D1", "D2"]},
            # the same content recorded again, later and slower: not new evidence
            {"ts": "2026-12-20T09:30:00Z", "kind": "evidence", "project": "demo", "id": "E-2",
             "task": self.TASK, "label": "verify", "exit_code": 2, "duration_s": 99.0},
            {"ts": "2026-12-20T09:31:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["verify"]},
            # the tree moved: new content
            {"ts": "2026-12-20T10:00:00Z", "kind": "evidence", "project": "demo", "id": "E-3",
             "task": self.TASK, "label": "verify", "exit_code": 2, "duration_s": 15.0},
            {"ts": "2026-12-20T10:05:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["verify"]},
            # another project, another kind, a line that is not JSON: none of them is ours
            {"ts": "2026-12-20T10:06:00Z", "kind": "dod.check", "project": "other",
             "task": self.TASK, "failing": ["verify"]},
            {"ts": "2026-12-20T10:07:00Z", "kind": "task.state", "project": "demo",
             "task": self.TASK},
            "not json at all",
        ]
        index = [
            {"id": "E-1", "at": "2026-12-20T09:00:00Z", "label": "verify", "task": self.TASK,
             "exit_code": 2, "duration_s": 12.5, "head": "aaaaaaa", "command": "make verify"},
            {"id": "E-2", "at": "2026-12-20T09:30:00Z", "label": "verify", "task": self.TASK,
             "exit_code": 2, "duration_s": 99.0, "head": "aaaaaaa", "command": "make verify"},
            {"id": "E-3", "at": "2026-12-20T10:00:00Z", "label": "verify", "task": self.TASK,
             "exit_code": 2, "duration_s": 15.0, "head": "bbbbbbb", "command": "make verify"},
        ]
        return [json.dumps(row) for row in journal + index]

    def test_rounds_are_derived_per_gap_with_the_evidence_each_had_by_then(self):
        derived = extract_real.build(self.stream(), "demo")
        rounds, counts = derived["rounds"], derived["counts"]
        self.assertEqual(counts["gaps"], 3)
        self.assertEqual(counts["rounds"], 5)
        self.assertEqual(counts["duplicate_check_events_collapsed"], 1)
        self.assertEqual(counts["same_second_rounds_collapsed"], 2)
        self.assertEqual(counts["evidence_joined"], 3)
        self.assertEqual(counts["evidence_unjoined"], 0)
        self.assertEqual(counts["pairs_with_a_record_between"], 2)
        verify = extract_real.gap_id("demo", self.TASK, "verify")
        mine = [record for record in rounds if record["gap"] == verify]
        self.assertEqual([record["round"] for record in mine], [1, 2, 3])
        self.assertEqual([record["at"] for record in mine],
                         ["2026-12-20T09:05:00Z", "2026-12-20T09:31:00Z",
                          "2026-12-20T10:05:00Z"])
        self.assertEqual([len(record["evidence"]) for record in mine], [1, 1, 2])
        self.assertEqual(mine[0]["evidence"], mine[1]["evidence"])
        self.assertTrue(set(mine[0]["evidence"]) < set(mine[2]["evidence"]))
        for item in ["D1", "D2"]:
            gap = extract_real.gap_id("demo", self.TASK, item)
            self.assertEqual([record["round"] for record in rounds if record["gap"] == gap], [1])
        self.assertEqual(derived["gap_items"],
                         {extract_real.gap_id("demo", self.TASK, "verify"): "verify",
                          extract_real.gap_id("demo", self.TASK, "D1"): "D1",
                          extract_real.gap_id("demo", self.TASK, "D2"): "D2"})
        decision = decide.decide(rounds)
        self.assertEqual(hints_of(decision), [[verify, 1, 2]])

    def test_the_derivation_is_the_same_every_time_and_leaks_nothing(self):
        first = extract_real.build(self.stream(), "demo")
        again = extract_real.build(self.stream(), "demo")
        self.assertEqual(first, again)
        text = json.dumps(first)
        for secret in [self.TASK, "E-1", "E-2", "E-3", "make verify", "aaaaaaa", "bbbbbbb",
                       "demo"]:
            self.assertNotIn(secret, text)
        for record in first["rounds"]:
            self.assertRegex(record["gap"], r"^gap-[0-9a-f]{12}$")

    def test_a_longer_run_of_the_same_check_is_not_new_evidence(self):
        base = {"command": "make verify", "exit_code": 2, "head": "aaaaaaa", "label": "verify"}
        self.assertRegex(extract_real.content_digest(base), r"^sha256:[0-9a-f]{16}$")
        self.assertEqual(extract_real.content_digest(dict(base, duration_s=12.5, at="x")),
                         extract_real.content_digest(dict(base, duration_s=99.0, at="y")))
        self.assertNotEqual(extract_real.content_digest(dict(base, head="bbbbbbb")),
                            extract_real.content_digest(base))
        self.assertNotEqual(extract_real.content_digest(dict(base, exit_code=0)),
                            extract_real.content_digest(base))

    def test_an_evidence_record_without_an_index_row_still_counts(self):
        journal = [
            {"ts": "2026-12-20T09:00:00Z", "kind": "evidence", "project": "demo", "id": "E-9",
             "task": self.TASK, "label": "verify", "exit_code": 0, "duration_s": 1.0},
            {"ts": "2026-12-20T09:05:00Z", "kind": "dod.check", "project": "demo",
             "task": self.TASK, "failing": ["verify"]},
        ]
        derived = extract_real.build([json.dumps(row) for row in journal], "demo")
        self.assertEqual(derived["counts"]["evidence_unjoined"], 1)
        self.assertEqual(len(derived["rounds"]), 1)
        self.assertEqual(len(derived["rounds"][0]["evidence"]), 1)

    def test_reading_the_history_only_up_to_an_instant(self):
        # The same stream cut at the second round: the third round and the evidence recorded
        # after the cut are not read, and a row without a timestamp is left out.
        cut = decide.instant("2026-12-20T09:31:00Z")
        derived = extract_real.build(self.stream() + ['{"kind": "evidence", "project": "demo"}'],
                                     "demo", cut)
        self.assertEqual(derived["counts"]["check_events"], 4)
        self.assertEqual(derived["counts"]["evidence_events"], 2)
        self.assertEqual(derived["counts"]["index_records"], 2)
        self.assertEqual(derived["counts"]["rounds"], 4)
        verify = extract_real.gap_id("demo", self.TASK, "verify")
        mine = [record for record in derived["rounds"] if record["gap"] == verify]
        self.assertEqual([record["round"] for record in mine], [1, 2])
        self.assertEqual([len(record["evidence"]) for record in mine], [1, 1])
        self.assertEqual(decide.decide(derived["rounds"])["hints"][0]["rounds"], [1, 2])

    def test_an_unreadable_cut_is_refused(self):
        done = subprocess.run([PYTHON, "-B", EXTRACT, "--project", "demo", "--until", "yesterday"],
                              input="\n".join(self.stream()) + "\n", text=True, capture_output=True)
        self.assertEqual(done.returncode, 2)
        self.assertIn("--until", done.stderr)
        self.assertEqual(done.stdout, "")

    def test_a_stream_without_the_project_is_refused(self):
        done = subprocess.run([PYTHON, "-B", EXTRACT, "--project", "demo"], input="",
                              text=True, capture_output=True)
        self.assertEqual(done.returncode, 2)
        self.assertIn("no `dod.check` event", done.stderr)
        self.assertEqual(done.stdout, "")

    def test_the_command_line_prints_one_envelope(self):
        done = subprocess.run([PYTHON, "-B", EXTRACT, "--project", "demo"],
                              input="\n".join(self.stream()) + "\n", text=True, capture_output=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        envelope = json.loads(done.stdout)
        self.assertEqual(envelope["schema"], decide.SCHEMA_ROUNDS)
        self.assertEqual(envelope["provenance"]["kind"], "real-history")
        self.assertEqual(len(envelope["provenance"]["gap_items"]), 3)
        self.assertEqual(len(envelope["rounds"]), 5)
        self.assertNotIn(self.TASK, done.stdout)


class TheSchema(unittest.TestCase):
    def test_the_schema_agrees_with_the_code(self):
        defs = SCHEMA["$defs"]
        self.assertEqual(defs["envelope"]["properties"]["schema"]["const"], decide.SCHEMA_ROUNDS)
        self.assertEqual(defs["decision"]["properties"]["schema"]["const"], decide.SCHEMA_DECISION)
        self.assertEqual(defs["refusal"]["properties"]["schema"]["const"], decide.SCHEMA_REFUSAL)
        self.assertEqual(defs["decision"]["properties"]["rule"]["const"], decide.RULE)
        self.assertEqual(defs["refusal"]["properties"]["rule"]["const"], decide.RULE)
        self.assertEqual(defs["hint"]["properties"]["action"]["const"], decide.ACTION)
        self.assertEqual(defs["refusal"]["properties"]["reason"]["enum"],
                         list(decide.REFUSAL_REASONS))
        self.assertEqual(defs["digest"]["pattern"], decide._DIGEST.pattern)
        self.assertEqual(defs["instant"]["pattern"], decide._INSTANT.pattern)
        self.assertEqual(defs["round"]["required"], ["gap", "round", "at", "evidence"])
        self.assertEqual(defs["gap_decision"]["properties"]["verdict"]["enum"],
                         [decide.ACTION, decide.CONTINUE])

    def test_every_decision_and_refusal_has_the_documented_shape(self):
        decision = decide.decide([
            rd("g", 1, "2026-12-20T10:00:00Z", [A]),
            rd("g", 2, "2026-12-20T11:00:00Z", [A]),
        ])
        self.assertEqual(set(decision), set(SCHEMA["$defs"]["decision"]["required"]))
        row = decision["gaps"][0]
        self.assertEqual(set(row), set(SCHEMA["$defs"]["gap_decision"]["required"]))
        self.assertEqual(set(row["trail"][0]), set(SCHEMA["$defs"]["trail_step"]["required"]))
        self.assertEqual(set(decision["hints"][0]), set(SCHEMA["$defs"]["hint"]["required"]))
        refusal = refuse([rd("g", 1, "2026-12-20T10:00:00Z", [A]), rd("g", 0, "x", [A])])
        self.assertLessEqual(set(SCHEMA["$defs"]["refusal"]["required"]), set(refusal))
        self.assertLessEqual(set(refusal), set(SCHEMA["$defs"]["refusal"]["properties"]))


def main():
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        name = case.id().split(".")[-1]
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    print("rec02 tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
