#!/usr/bin/env python3
"""Checks the committed RSI-008 results against a fresh recomputation.

Standard library only; no network, no model calls, never touches the real home.
Run from the repository root: python3 experiments/rsi-008/tests/test_results.py
Prints `rsi008 tests: <passed>/<total>` on the last line; exit 1 on any failure.
"""

import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(ROOT))
sys.path.insert(0, ROOT)

import analyze  # noqa: E402
import must_have  # noqa: E402

RESULTS = os.path.join(ROOT, "results")


def load(name):
    with open(os.path.join(RESULTS, name), encoding="utf-8") as fh:
        return json.load(fh)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


class FreezeTest(unittest.TestCase):
    def test_freeze_hashes_match_the_frozen_files(self):
        with open(os.path.join(ROOT, "FREEZE.json"), encoding="utf-8") as fh:
            freeze = json.load(fh)
        for name, want in freeze["sha256"].items():
            self.assertEqual(sha256(os.path.join(ROOT, name)), want, name)
        self.assertFalse(freeze["holdout_seen_before_freeze"])

    def test_every_amended_frozen_file_still_shows_its_frozen_hash(self):
        # A frozen file may only differ from its freeze-time hash through a declared
        # amendment that keeps the original hash visible with a reason. The hash check
        # above is unchanged: nothing under FREEZE.json's sha256 can move silently.
        with open(os.path.join(ROOT, "FREEZE.json"), encoding="utf-8") as fh:
            freeze = json.load(fh)
        for entry in freeze.get("amendments", []):
            name = entry["file"]
            self.assertIn(name, freeze["sha256"], name)
            self.assertEqual(freeze["sha256"][name], entry["amended_sha256"], name)
            self.assertEqual(sha256(os.path.join(ROOT, name)), entry["amended_sha256"], name)
            self.assertNotEqual(entry["frozen_sha256"], entry["amended_sha256"], name)
            self.assertTrue(entry["reason"].strip(), name)
            self.assertTrue(entry["amended_at_utc"].strip(), name)

    def test_the_frozen_scenarios_and_splits_are_whole(self):
        with open(os.path.join(ROOT, "scenarios.json"), encoding="utf-8") as fh:
            data = json.load(fh)
        ids = [s["id"] for s in data["scenarios"]]
        self.assertEqual(len(ids), len(set(ids)))
        splits = {}
        for s in data["scenarios"]:
            splits.setdefault(s["split"], []).append(s["id"])
            for key in ("id", "split", "source", "role", "name", "engineer_id", "layer", "title", "goal", "dod", "next_step", "keyphrases"):
                self.assertIn(key, s, "%s has %s" % (s["id"], key))
        self.assertEqual(len(splits["exploration"]), 4)
        self.assertEqual(len(splits["holdout"]), 2)


class ResultsTest(unittest.TestCase):
    def test_brief_results_have_no_machine_path(self):
        with open(os.path.join(RESULTS, "brief.json"), encoding="utf-8") as fh:
            text = fh.read()
        self.assertNotIn("/Users/", text)
        self.assertNotIn("/var/folders/", text)
        self.assertNotIn("/private/tmp/", text)

    def test_probe_results_cover_every_scenario_arm_and_repeat(self):
        probe = load("probe.json")
        with open(os.path.join(ROOT, "scenarios.json"), encoding="utf-8") as fh:
            scenarios = {s["id"] for s in json.load(fh)["scenarios"]}
        runs = [r for r in probe["runs"] if "error" not in r]
        self.assertEqual(len(runs), len(scenarios) * 2 * 2)
        seen = {(r["scenario"], r["arm"], r["run"]) for r in runs}
        for sid in scenarios:
            for arm in ("default", "trimmed"):
                for run in (1, 2):
                    self.assertIn((sid, arm, run), seen)
        for run in runs:
            self.assertTrue(run["first"]["tokens_known"], run["scenario"])
            self.assertIsNotNone(run["first"]["first_call_input_tokens"])
            self.assertIsNotNone(run["resume"]["first_call_input_tokens"])

    def test_committed_analysis_equals_a_fresh_rule_application(self):
        with tempfile.TemporaryDirectory() as out:
            target = os.path.join(out, "analysis.json")
            proc = subprocess.run(
                [sys.executable, os.path.join(ROOT, "analyze.py"), "--out", target, "--quiet"],
                capture_output=True, text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            with open(target, encoding="utf-8") as fh:
                fresh = json.load(fh)
        committed = load("analysis.json")
        self.assertEqual(fresh["rule"], committed["rule"])
        self.assertEqual(fresh["outcome"], committed["outcome"])
        self.assertEqual(fresh["brief_summary"], committed["brief_summary"])
        for split in ("exploration", "holdout", "all"):
            self.assertEqual(
                fresh["probe"][split]["median_saved_pct_first_call_input"],
                committed["probe"][split]["median_saved_pct_first_call_input"],
            )

    def test_the_recorded_outcome_is_not_met_with_the_frozen_rule(self):
        analysis = load("analysis.json")
        self.assertEqual(analysis["outcome"], "not_met")
        # The character proxy clears 30%; the real first-call input tokens do not.
        self.assertTrue(analysis["rule"]["primary_saved_chars_ge_30"])
        self.assertFalse(analysis["rule"]["primary_saved_first_call_input_ge_30"])
        # No cost is shifted later: every gate holds.
        for gate in (
            "gate_no_veto",
            "gate_resume_not_worse",
            "gate_re_reads_not_worse",
            "gate_whole_session_not_worse",
            "gate_human_interventions_not_worse",
        ):
            self.assertTrue(analysis["rule"][gate], gate)
        # The baseline's brief is vetoed on the holdout; the trimmed brief is never vetoed.
        self.assertTrue(analysis["brief_summary"]["holdout"]["default_vetoed"] >= 1)
        self.assertEqual(analysis["brief_summary"]["all"]["trimmed_vetoed"], 0)


class RecheckTest(unittest.TestCase):
    def test_the_normalised_answer_check_is_what_the_analysis_uses(self):
        probe = load("probe.json")
        analysis = load("analysis.json")
        # The trimmed arm's vetoed count in the analysis is zero: recheck.json cleared the
        # hyphen-only misses, and the analysis merged them.
        self.assertEqual(analysis["probe"]["all"]["first"]["trimmed"]["vetoed"], 0)
        self.assertEqual(analysis["probe"]["all"]["resume"]["trimmed"]["vetoed"], 0)
        # The default arm still has vetoed briefs from missing pending approvals.
        self.assertGreater(analysis["probe"]["all"]["first"]["default"]["vetoed"], 0)
        self.assertEqual(analysis["probe"]["all"]["resume"]["default"]["vetoed"], 4)
        # Recheck changed only task_and_goal and only where a hyphen/case mismatch was.
        with open(os.path.join(RESULTS, "recheck.json"), encoding="utf-8") as fh:
            recheck = json.load(fh)
        self.assertGreaterEqual(recheck["changed_phases"], 1)

    def test_must_have_veto_rule_holds_on_the_recorded_briefs(self):
        with open(os.path.join(RESULTS, "brief.json"), encoding="utf-8") as fh:
            brief = json.load(fh)
        for sid, entry in brief["scenarios"].items():
            if entry["default"]["vetoed"]:
                self.assertTrue(entry["default"]["missing"], sid)
            self.assertFalse(entry["trimmed"]["vetoed"], sid)
            d = entry["default"]["chars"]
            t = entry["trimmed"]["chars"]
            self.assertLess(t, d, sid)


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    runner = unittest.TextTestRunner(verbosity=1)
    result = runner.run(suite)
    total = result.testsRun
    failed = len(result.failures) + len(result.errors)
    print("rsi008 tests: %d/%d" % (total - failed, total))
    sys.exit(1 if failed else 0)
