import unittest

from policy import prompt, restore_checkpoint, retry_prompt
from replay import calibration, metrics, read, validate


class Experiment(unittest.TestCase):
    def test_handoff(self):
        q = "只覆盖成功路径？还要保留空值。"
        self.assertNotIn("空值", prompt("B", 1, q, "TestEmpty"))
        self.assertIn(q, prompt("C", 1, q, "TestEmpty"))
        self.assertNotIn("TestEmpty", prompt("D", 2, q, "TestEmpty"))
        self.assertIn("TestEmpty", prompt("E", 2, q, "TestEmpty"))

    def test_failure_policy(self):
        def retry(arm, package=True):
            return retry_prompt(arm, "q", package, False, "undefined: X", "0_0")
        self.assertIsNone(retry("C", False))
        self.assertIsNone(retry("D"))
        self.assertIn("undefined", retry("D", False))
        self.assertIn("undefined", retry("E"))
        self.assertIn("Class=compile", retry("F", False))
        self.assertIsNone(restore_checkpoint("E", False, "0_0"))
        self.assertEqual(restore_checkpoint("F", False, "0_0"), "0_0")
        self.assertIsNone(restore_checkpoint("F", True, "0_0"))

    def test_recovery_is_not_retention(self):
        rows = [dict(trace=t, production=p, tokens="10", uncached="3")
                for t, p in (("101", "1"), ("011", "1"), ("111", "1"), ("001", "0"))]
        self.assertEqual(metrics(rows), (4, 1, 2, 3, 40, 13))
        self.assertIsNone(metrics(rows[-1:])[-1])

    def test_snapshot(self):
        groups = calibration(read("calibration.csv"))
        self.assertEqual([sum(x["end"] == "error_max_turns" for x in g)
                          for g in groups.values()], [13, 10, 4])
        chains, attempts = read("chains.csv"), read("attempts.csv")
        validate(chains, attempts)
        self.assertEqual(metrics(chains), (36, 2, 2, 3, 141010445, 47003482))
        with self.assertRaisesRegex(ValueError, "missing 204"):
            validate(chains, attempts, final=True)

    def test_bad_receipts(self):
        chains, attempts = read("chains.csv"), read("attempts.csv")
        for bad in (attempts[1:], attempts + attempts[:1],
                    [dict(attempts[0], model="alias")] + attempts[1:],
                    [dict(attempts[0], tokens="999999999")] + attempts[1:]):
            with self.assertRaises(ValueError):
                validate(chains, bad)


if __name__ == "__main__":
    unittest.main()
