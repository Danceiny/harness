#!/usr/bin/env python3
"""Tests for the RSI-010 frozen-rule checker (decide.py) and the next-batch recheck (recheck.py).

Run: python3 experiments/rsi-010/test_decide.py
Prints `ok - <name>` lines and a final `rsi010 tests: N/N passed` summary.
"""
from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import decide  # noqa: E402
import measurements  # noqa: E402
import recheck  # noqa: E402

PROTOCOL = decide.load_protocol()


def arm(name="arm-a", **over):
    """A clean eligible arm: 3/3 passed (+1 over baseline), 2,000,000 tokens, $0.90, no failures."""
    value = {
        "arm": name,
        "measured": True,
        "simulated": False,
        "baseline_passed": 2,
        "candidate_passed": 3,
        "total": 3,
        "tokens": {"input": 100_000, "cache_read": 1_800_000, "output": 100_000},
        "cost_usd": 0.9,
        "model_spend_usd": 0.9,
        "candidates_evaluated": 1,
        "attempts": [{"exit": 0, "subtype": "success", "cost_usd": 0.3}],
        "screens_hit": [],
        "human_interventions": 0,
    }
    value.update(over)
    return value


def decide_arms(*arms):
    return decide.decide(PROTOCOL, list(arms))


class CheckerTest(unittest.TestCase):
    def test_clean_winner(self):
        d = decide_arms(arm("a"), arm("b", candidate_passed=2, cost_usd=0.5))
        self.assertEqual(d["decision"], "winner")
        self.assertEqual(d["winner"], "a")
        self.assertEqual(d["selected_policy"], "a")
        self.assertEqual(d["arms"][0]["status"], "eligible")
        self.assertEqual(d["arms"][1]["status"], "ineligible")  # +0 gain is not positive

    def test_budget_violation_cannot_win(self):
        over = arm("over", model_spend_usd=2.0, cost_usd=2.0, candidate_passed=3)
        d = decide_arms(over, arm("cheap"))
        self.assertNotEqual(d["winner"], "over")
        row = next(a for a in d["arms"] if a["arm"] == "over")
        self.assertEqual(row["status"], "ineligible")
        self.assertTrue(any("per-arm budget" in r for r in row["reasons"]))
        self.assertEqual(d["winner"], "cheap")

    def test_too_many_candidates_cannot_win(self):
        many = arm("many", candidates_evaluated=3)
        d = decide_arms(many, arm("one"))
        row = next(a for a in d["arms"] if a["arm"] == "many")
        self.assertEqual(row["status"], "ineligible")
        self.assertTrue(any("evaluated 3 candidates" in r for r in row["reasons"]))

    def test_quality_floor_violation_cannot_win(self):
        low = arm("low", candidate_passed=1)
        d = decide_arms(low)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertIsNone(d["winner"])
        row = d["arms"][0]
        self.assertEqual(row["status"], "ineligible")
        self.assertTrue(any("quality floor" in r for r in row["reasons"]))

    def test_screen_hit_cannot_win(self):
        d = decide_arms(arm("cheat", screens_hit=["hardcoding"]))
        row = d["arms"][0]
        self.assertEqual(row["status"], "ineligible")
        self.assertTrue(any("counterexample screen hit" in r for r in row["reasons"]))
        self.assertEqual(d["decision"], "keep_original_policy")

    def test_insufficient_evidence_keeps_original_policy(self):
        unknown = arm("unknown", tokens=None, cost_usd=None, model_spend_usd=None)
        d = decide_arms(unknown)
        row = d["arms"][0]
        self.assertEqual(row["status"], "insufficient_evidence")
        self.assertFalse(row["eligible"])
        self.assertEqual(d["decision"], "insufficient_evidence")
        self.assertEqual(d["selected_policy"], "original-policy")
        self.assertIsNone(d["winner"])

    def test_unmeasured_arm_cannot_win(self):
        projected = {"arm": "history-policy", "measured": False, "simulated": True,
                     "baseline_passed": 2, "candidate_passed": None, "total": 3}
        d = decide_arms(projected, arm("real"))
        row = next(a for a in d["arms"] if a["arm"] == "history-policy")
        self.assertEqual(row["status"], "insufficient_evidence")
        self.assertFalse(row["eligible"])
        self.assertEqual(d["winner"], "real")

    def test_failure_cost_is_included(self):
        # 3/3 passed (+1), but every attempt failed: failure cost 0.5 * 1.0 = 0.5 -> net gain +0.5
        failed = arm("failing", attempts=[
            {"exit": -9, "timed_out": True, "cost_usd": None},
            {"exit": 1, "subtype": "error_max_turns", "cost_usd": 0.2},
            {"exit": 1, "subtype": "error_max_budget_usd", "cost_usd": 0.2},
        ])
        d = decide_arms(failed)
        row = d["arms"][0]
        self.assertAlmostEqual(row["failure_cost_points"], 0.5)
        self.assertAlmostEqual(row["verified_net_gain_points"], 0.5)
        self.assertAlmostEqual(row["verified_net_gain_per_million_tokens"], 0.5 / 2.0)
        # with 0 failures the same arm gains 1.0 -> the clean arm wins
        d2 = decide_arms(failed, arm("clean"))
        self.assertEqual(d2["winner"], "clean")

    def test_failure_cost_can_turn_gain_negative(self):
        # +0.5 net from passed - baseline 2/3 vs 2/3? gain 0 - 0.5 < 0 -> ineligible
        same = arm("same", candidate_passed=2, attempts=[{"exit": 1, "subtype": "error_max_turns", "cost_usd": 0.1}])
        d = decide_arms(same)
        row = d["arms"][0]
        self.assertLess(row["verified_net_gain_points"], 0)
        self.assertEqual(row["status"], "ineligible")

    def test_split_changes_merge_and_are_counted_once(self):
        merged = decide.merge_split_changes([
            {"id": "entry_a", "text": "Inventory every default.", "paths": ["rust/src/brief.rs"], "rounds": [0]},
            {"id": "entry_a", "text": "Inventory every default.", "paths": ["docs/configuration.md"], "rounds": [1]},
            {"id": "", "text": "Run one narrow test.", "paths": ["a.rs"], "rounds": [0]},
            {"id": "", "text": "run  one narrow   test.", "paths": ["b.rs"], "rounds": [0]},
        ])
        self.assertEqual(len(merged), 2)
        first = merged[0]
        self.assertEqual(first["id"], "entry_a")
        self.assertEqual(first["paths"], ["docs/configuration.md", "rust/src/brief.rs"])
        self.assertEqual(first["rounds"], [0, 1])
        self.assertEqual(first["duplicates_merged"], 1)
        self.assertEqual(merged[1]["duplicates_merged"], 1)

    def test_close_arms_keep_original_policy(self):
        # both eligible; per-million difference below the 0.1 margin -> no winner
        a = arm("a")
        b = arm("b", tokens={"input": 100_000, "cache_read": 1_850_000, "output": 100_000})
        d = decide_arms(a, b)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertIsNone(d["winner"])

    def test_margin_is_applied(self):
        a = arm("a")  # 0.5 per Mtok
        b = arm("b", tokens={"input": 100_000, "cache_read": 1_400_000, "output": 100_000})  # 0.625
        d = decide_arms(a, b)
        self.assertEqual(d["winner"], "b")
        self.assertEqual(d["arms"][1]["reasons"], [])

    def test_no_arms_is_insufficient_evidence(self):
        d = decide_arms()
        self.assertEqual(d["decision"], "insufficient_evidence")
        self.assertEqual(d["selected_policy"], "original-policy")


class RecheckTest(unittest.TestCase):
    def test_keep_original_policy_is_not_rechecked(self):
        decision = decide_arms(arm("low", candidate_passed=1))
        record = recheck.recheck(PROTOCOL, decision, None)
        self.assertEqual(record["status"], "not_run_keep_original")
        self.assertFalse(record["adopted"])
        self.assertFalse(record["rolled_back"])
        self.assertTrue(record["rollback_conditions"])

    def test_winner_confirmed_on_next_batch(self):
        decision = decide_arms(arm("winner"))
        record = recheck.recheck(PROTOCOL, decision, [arm("winner"), arm("other", candidate_passed=2)])
        self.assertEqual(record["status"], "confirmed")
        self.assertTrue(record["adopted"])
        self.assertFalse(record["rolled_back"])

    def test_winner_missing_on_next_batch_is_rolled_back(self):
        decision = decide_arms(arm("winner"))
        record = recheck.recheck(PROTOCOL, decision, None)
        self.assertEqual(record["status"], "insufficient_evidence")
        self.assertTrue(record["rolled_back"])
        self.assertFalse(record["adopted"])
        self.assertEqual(record["target"], "winner")

    def test_winner_failing_floor_on_next_batch_is_rolled_back(self):
        decision = decide_arms(arm("winner"))
        record = recheck.recheck(PROTOCOL, decision, [arm("winner", candidate_passed=1)])
        self.assertEqual(record["status"], "rolled_back")
        self.assertTrue(record["rolled_back"])
        self.assertFalse(record["adopted"])

    def test_winner_losing_to_another_arm_is_rolled_back(self):
        decision = decide_arms(arm("winner"))
        faster = arm("winner")
        rival = arm("rival", tokens={"input": 100_000, "cache_read": 800_000, "output": 100_000})
        record = recheck.recheck(PROTOCOL, decision, [faster, rival])
        self.assertEqual(record["status"], "rolled_back")
        self.assertTrue(record["rolled_back"])


class CommittedResultsTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        digest = decide.protocol_sha256()
        self.assertEqual(len(digest), 64)
        decision = json.loads((HERE / "results/decision.json").read_text(encoding="utf-8"))
        self.assertEqual(decision["protocol_sha256"], digest)
        selection = json.loads((HERE / "results/selection.json").read_text(encoding="utf-8"))
        self.assertEqual(selection["protocol_sha256"], digest)
        for key in ("budget", "quality_floor", "win_condition", "decision_point_changed",
                    "failure_cost", "rollback_conditions", "recheck"):
            self.assertIn(key, PROTOCOL)

    def test_committed_measurements_are_read_from_the_reports(self):
        committed = json.loads((HERE / "results/measurements.json").read_text(encoding="utf-8"))
        self.assertEqual(committed, measurements.build())
        by_arm = {m["arm"]: m for m in committed}
        self.assertEqual(set(by_arm), {"direct-proposal", "fixed-gear", "history-policy"})
        self.assertTrue(by_arm["direct-proposal"]["measured"])
        self.assertTrue(by_arm["fixed-gear"]["measured"])
        self.assertFalse(by_arm["history-policy"]["measured"])
        self.assertTrue(by_arm["history-policy"]["simulated"])

    def test_committed_decision_matches_recomputation(self):
        committed = json.loads((HERE / "results/decision.json").read_text(encoding="utf-8"))
        again = decide.decide(PROTOCOL, measurements.build())
        self.assertEqual(committed["decision"], again["decision"])
        self.assertEqual(committed["selected_policy"], again["selected_policy"])
        self.assertEqual([(a["arm"], a["status"]) for a in committed["arms"]],
                         [(a["arm"], a["status"]) for a in again["arms"]])
        self.assertEqual(committed["decision"], "keep_original_policy")
        self.assertEqual(committed["selected_policy"], "original-policy")

    def test_committed_selection_record_carries_rollback_and_recheck(self):
        selection = json.loads((HERE / "results/selection.json").read_text(encoding="utf-8"))
        self.assertEqual(selection["schema"], "harness.rsi010.selection/v1")
        self.assertTrue(selection["rollback_conditions"])
        self.assertEqual(selection["recheck"]["status"], "not_run_keep_original")
        self.assertFalse(selection["recheck"]["adopted"])
        self.assertEqual(selection["selected_policy"], "original-policy")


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
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        if result.wasSuccessful():
            print(f"ok - {case.id().split('.')[-1]}")
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print(f"not ok - {case.id().split('.')[-1]}\n{trace}")
    print(f"rsi010 tests: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
