"""Offline invariants. No model calls, project state or user settings."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import cases
from engine import check, src
from mechanisms import Ledger
from run import run
from score import evaluate


class Replay(unittest.TestCase):
    def test_restart_preserves_prior_requirements_only(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "history.json"
            ledger = Ledger(path)
            ledger.record(0, "inherited")
            ledger.record(1, "first")
            ledger.record(2, "second")
            resumed = Ledger(path)
            resumed.record(1, "first")
            self.assertIn("first", resumed.reminder(2))
            self.assertNotIn("second", resumed.reminder(2))
            self.assertEqual(
                resumed.regressions(2, [[1, "fail"], [2, "current"], [3, "future"]]),
                [[1, "fail"]],
            )
            with self.assertRaises(ValueError):
                resumed.record(0, "changed")
            with self.assertRaises(ValueError):
                resumed.record(4, "gap")

    def test_original_code_exposes_every_change(self):
        for task in ["brief", "hooks"]:
            code = (src / f"{task}.rs").read_text()
            error, bad, failed = check(task, code)
            self.assertFalse(error)
            self.assertEqual({x[0] for x in bad}, set(range(1, 7)))
            self.assertEqual(set(failed), set(range(1, 7)))
            self.assertTrue(all(x[0] in range(7) for x in cases.holdout(task)))

    def test_rejected_regression_retains_last_good_version(self):
        def ask(system, user, out):
            code = f"fn demo_{out.name[0]}() {{}}"
            out.write_text(
                json.dumps(
                    {
                        "result": code,
                        "error": False,
                        "model": ["claude-haiku-4-5"],
                        "cost": 0,
                        "ms": 1,
                        "usage": {
                            "input_tokens": 10,
                            "output_tokens": 2,
                            "cache_read_input_tokens": 1,
                            "cache_creation_input_tokens": 1,
                        },
                    }
                )
            )
            return code

        def grade(task, code):
            if "demo_4" in code:
                return "", [[1, 0, 1, 0]], [1]
            return "", [], [4] if "demo_3" in code else []

        with (
            tempfile.TemporaryDirectory() as d,
            patch("run.root", Path(d)),
            patch("run.ask", ask),
            patch("run.check", grade),
        ):
            (Path(d) / "logs").mkdir()
            (Path(d) / "contract.md").write_text("contract")
            for arm in "ABCD":
                run(("hooks", 1, arm))
                folder = Path(d) / "logs" / f"hooks-1-{arm}"
                handoff = (folder / "4.prompt").read_text()
                self.assertEqual(cases.hooks[1] in handoff, arm in "CD")
                r = evaluate(folder)
                self.assertEqual(r["calls"], 7 if arm == "D" else 6)
                self.assertEqual(r["tokens"], 14 * r["calls"])
                self.assertEqual(r["retry_tokens"], 14 if arm == "D" else 0)
                self.assertEqual(r["gate_hits"], int(arm == "D"))
                self.assertEqual(r["retained"], 4)
                self.assertEqual(r["initial"], 4 if arm == "D" else 5)
                self.assertEqual(r["final"], 1)
                if arm == "D":
                    self.assertEqual(
                        (folder / "4.rs").read_bytes(), (folder / "3.rs").read_bytes()
                    )


if __name__ == "__main__":
    unittest.main()
