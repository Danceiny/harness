#!/usr/bin/env python3
"""Checks RSI-008 round 2 (the offline bound on moving resident text out of the first turn).

Standard library only; no network, no model calls, never touches the real home.
Run from the repository root: python3 experiments/rsi-008/tests/test_round2.py
Prints `rsi008 round2 tests: <passed>/<total>` on the last line; exit 1 on any failure.
"""

import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(ROOT))
sys.path.insert(0, ROOT)

import bound  # noqa: E402
import decompose  # noqa: E402

RESULTS = os.path.join(ROOT, "results")


def load(name):
    with open(os.path.join(RESULTS, name), encoding="utf-8") as fh:
        return json.load(fh)


class ResidentTest(unittest.TestCase):
    def setUp(self):
        self.resident = load("resident.json")
        self.probe = load("probe.json")

    def test_every_frozen_scenario_is_decomposed_with_counts_that_match_the_texts(self):
        with open(os.path.join(ROOT, "scenarios.json"), encoding="utf-8") as fh:
            frozen = [s["id"] for s in json.load(fh)["scenarios"]]
        self.assertEqual([row["scenario"] for row in self.resident["scenarios"]], frozen)
        for row in self.resident["scenarios"]:
            for name, part in row["parts"].items():
                self.assertEqual(part["chars"], len(part["text"]), (row["scenario"], name))

    def test_the_resident_text_is_the_same_in_every_scenario_and_the_repository_gets_none(self):
        contracts = {row["parts"]["contract_block"]["text"] for row in self.resident["scenarios"]}
        skills = {row["parts"]["skill_listing"]["text"] for row in self.resident["scenarios"]}
        self.assertEqual(len(contracts), 1)
        self.assertEqual(len(skills), 1)
        contract = contracts.pop()
        self.assertTrue(contract.startswith("<!-- harness:begin -->"))
        self.assertTrue(contract.rstrip().endswith("<!-- harness:end -->"))
        self.assertTrue(skills.pop().startswith("harness: "))
        for row in self.resident["scenarios"]:
            self.assertEqual(row["repo_instruction_files"], [], row["scenario"])

    def test_the_rebuilt_brief_is_the_brief_round_one_recorded(self):
        # The rebuilt first-turn brief equals round 1's recorded one (approval ids masked),
        # except where round 1's longer real handoff path pushed a line out of the
        # character budget: H1-long-compact's `Waiting:` line, round 1's recorded veto.
        recorded = {
            run["scenario"]: run["first"]["brief_text"]
            for run in self.probe["runs"] if run["arm"] == "default" and run["run"] == 1
        }
        for row in self.resident["scenarios"]:
            rebuilt = row["parts"]["brief"]["text"]
            same = decompose.mask_ids(rebuilt) == decompose.mask_ids(recorded[row["scenario"]])
            self.assertEqual(row["brief_matches_recorded"], same, row["scenario"])
            if row["scenario"] == "H1-long-compact":
                self.assertEqual(row["brief_diff_vs_recorded"], ["+Waiting: approvals pending: R-<id> (publish)."])
            else:
                self.assertTrue(same, row["scenario"])
                self.assertEqual(row["brief_diff_vs_recorded"], [], row["scenario"])

    def test_no_machine_path_is_recorded(self):
        with open(os.path.join(RESULTS, "resident.json"), encoding="utf-8") as fh:
            text = fh.read()
        for marker in ("/tmp/", "/var/folders/", "/Users/", "/home/"):
            self.assertNotIn(marker, text)


class BoundTest(unittest.TestCase):
    def setUp(self):
        self.bound = load("bound.json")

    def test_the_committed_bound_equals_a_fresh_computation(self):
        self.assertEqual(self.bound, bound.compute(load("probe.json"), load("resident.json")))

    def test_the_ratio_is_measured_from_the_recorded_pairs(self):
        pairs = self.bound["pairs"]
        self.assertEqual(len(pairs), 6)
        for pair in pairs:
            self.assertGreater(pair["delta_tokens"], 0, pair["scenario"])
            self.assertGreater(pair["delta_brief_chars"], 0, pair["scenario"])
        ratios = self.bound["ratios"]
        self.assertEqual(ratios["densest_tokens_per_char"], max(p["tokens_per_char"] for p in pairs))
        self.assertLessEqual(ratios["pooled_tokens_per_char"], ratios["densest_tokens_per_char"])

    def test_the_hypothesis_is_falsified_offline(self):
        summary = self.bound["summary"]
        decision = self.bound["decision"]
        self.assertEqual(decision["outcome"], "falsified_offline")
        self.assertFalse(decision["paid_run_needed"])
        # The admissible sets stay under 30% even at the densest recorded ratio, in every scenario.
        for key in ("falsifier_arm", "best_case"):
            self.assertTrue(summary[key]["admissible"], key)
            self.assertLess(summary[key]["max_saving_densest"], bound.THRESHOLD, key)
        self.assertLess(summary["falsifier_arm"]["median_saving_densest"], summary["best_case"]["median_saving_densest"])
        # Reaching 30% would need a ratio no recorded pair comes near (chars per token).
        self.assertLess(summary["best_case"]["median_break_even_chars_per_token"],
                        self.bound["ratios"]["densest_chars_per_token"] * 0.75)

    def test_the_rows_that_would_reach_30_percent_are_marked_inadmissible(self):
        summary = self.bound["summary"]
        for key, row in summary.items():
            if row["median_saving_densest"] >= bound.THRESHOLD:
                self.assertFalse(row["admissible"], key)

    def test_the_agent_tools_own_prompt_is_most_of_the_first_call(self):
        for row in self.bound["scenarios"]:
            remainder = row["decomposition_tokens_estimate"]["agent_tool_fixed_remainder"]
            self.assertGreater(remainder / row["default_first_call_input_tokens"], 0.70, row["scenario"])

    def test_todays_resident_text_does_not_reopen_the_question(self):
        # The bound was computed on round 1's binary. Today's contract and skill listing,
        # put in its place, must still leave the best case under 30% at the densest ratio;
        # if they grow enough to cross it, moving them out is worth a paid run again.
        with open(os.path.join(REPO, "rust", "data", "contract.md"), encoding="utf-8") as fh:
            contract = "<!-- harness:begin -->\n" + fh.read() + "<!-- harness:end -->\n"
        with open(os.path.join(REPO, "rust", "data", "skill", "SKILL.md"), encoding="utf-8") as fh:
            listing, _body = decompose.split_skill(fh.read())
        resident = load("resident.json")
        for row in resident["scenarios"]:
            row["parts"]["contract_block"] = {"chars": len(contract), "text": contract}
            row["parts"]["skill_listing"] = {"chars": len(listing), "text": listing}
        today = bound.compute(load("probe.json"), resident)
        self.assertLess(today["summary"]["best_case"]["max_saving_densest"], bound.THRESHOLD)
        self.assertEqual(today["decision"]["outcome"], "falsified_offline")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    total = result.testsRun
    failed = len(result.failures) + len(result.errors)
    print("rsi008 round2 tests: %d/%d" % (total - failed, total))
    sys.exit(0 if failed == 0 else 1)
