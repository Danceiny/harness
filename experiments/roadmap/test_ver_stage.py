"""Regression gates for the roadmap verifier bridge."""
import unittest
from unittest.mock import patch

import ver_stage


class VerifierStageTest(unittest.TestCase):
    row = {"case_id": "H04", "expected": "current", "observed": "stale", "route": "agent"}

    def test_provenance_and_controls(self):
        result = ver_stage.replay(self.row)
        self.assertEqual(result["route"], "agent")
        self.assertEqual(result["rule_id"], "revision-mismatch")
        report = result["verifier"]
        self.assertEqual(report["attribution_rule"], "R-FALSE-ACCEPT")
        self.assertEqual(report["baseline"], "pass")
        self.assertEqual(report["candidate"], "fail")
        self.assertEqual(report["controls"], {"other": "fail", "repair": "pass", "missing": "insufficient"})
        self.assertEqual(report["candidate_digest"], ver_stage.verifier.version_digest(result["candidate"]))
        changed = ver_stage.replay(dict(self.row, observed="older"))
        self.assertNotEqual(result["regression_id"], changed["regression_id"])

    def test_invalid_evidence_cannot_create_a_false_accept(self):
        for observation in (None, "", "  ", "current", 123):
            with self.subTest(observation=observation), self.assertRaises(ValueError):
                ver_stage.replay(dict(self.row, observed=observation))

    def test_reject_everything_cannot_pass_the_controls(self):
        bad_rule = {"id": "revision-mismatch", "priority": 1, "verdict": "fail",
                    "when": {"field": "case_id", "op": "present"}}
        with patch.object(ver_stage.derive, "build_rules", return_value=([bad_rule], [], [])):
            with self.assertRaisesRegex(ValueError, "blind controls"):
                ver_stage.replay(self.row)


if __name__ == "__main__":
    unittest.main()
