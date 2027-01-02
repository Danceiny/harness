"""Black-box tests of the read-only task routing evaluator."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).with_name("task-lifecycle-replay.py")
LABEL = {"id": "M-42", "parts": [
    {"part_id": "git", "route": "step"},
    {"part_id": "balance", "route": "new"},
    {"part_id": "progress", "route": "continue", "target": "T-payment"}]}


class Replay(unittest.TestCase):
    def check(self, label, observed, code):
        with tempfile.TemporaryDirectory() as d:
            expected, actual = Path(d) / "labels", Path(d) / "observations"
            expected.write_text(json.dumps(label))
            actual.write_text("\n".join(map(json.dumps, observed)))
            run = subprocess.run([sys.executable, str(TOOL), str(expected), str(actual)],
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, code, run.stderr + run.stdout)
            self.assertNotIn("private prompt", run.stdout)
            return json.loads(run.stdout) if run.stdout else None

    def test_preview_is_not_a_rollout_verdict(self):
        actual = dict(LABEL, dry_run=True, reason="private prompt")
        actual["parts"] = [dict(p, target="T-allocated") if p["route"] == "new" else p
                           for p in LABEL["parts"]]
        result = self.check(LABEL, [actual], 3)
        self.assertIsNone(result["counts"]["unauthorized_releases"])
        self.assertIsNone(result["manual_calls_per_measured_message"])

    def test_release_and_call_count(self):
        observed = dict(LABEL, manual_calls=0, duplicate_tasks=0,
                        unauthorized_releases=0, released=False)
        self.check(dict(LABEL, released=False), [observed], 0)
        result = self.check(dict(LABEL, released=False), [dict(observed, released=True)], 1)
        self.assertEqual(result["counts"]["false_releases"], 1)

    def test_lost_work_and_spurious_reopen(self):
        actual = {"id": "M-42", "parts": [
            {"part_id": "git", "route": "new"},
            {"part_id": "progress", "route": "reopen", "target": "T-payment"}]}
        result = self.check(LABEL, [actual], 1)["counts"]
        self.assertEqual(result["missed_responsibilities"], 2)
        self.assertEqual(result["unnecessary_tasks"], 1)
        self.assertEqual(result["false_reopens"], 1)

    def test_bad_target_and_missing_sample(self):
        actual = dict(LABEL, parts=LABEL["parts"][:2] + [
            {"part_id": "progress", "route": "continue", "target": "T-wrong"}])
        self.assertEqual(self.check(LABEL, [actual], 1)["counts"]["wrong_targets"], 1)
        self.assertEqual(self.check(LABEL, [], 1)["counts"]["missing_messages"], 1)
        self.check(LABEL, [actual, actual], 2)


if __name__ == "__main__":
    unittest.main()
