"""Offline DoD replay fixtures. Run with python3 scripts/dod-metrics-test.py."""
from pathlib import Path
import runpy
import unittest

summarize = runpy.run_path(str(Path(__file__).with_name("dod-metrics.py")))["summarize"]


def label(task="B", close=True, verify=False):
    return dict(task=task, should_close=close, should_verify={".": verify})


def attempt(*items, task="B", number=1, closed=True, entry="done"):
    return dict(task=task, attempt=number, entry=entry, closed=closed, results=list(items))


SKIP = dict(id="untouched", reason="inherited_unchanged", repository=".")
CACHED = dict(id="verify", reason="verification_cached", repository=".")


class Metrics(unittest.TestCase):
    def test_first_done_drives_closure_and_retries_are_separate(self):
        labels = [label(), label("clean")]
        # One real command is visible in two records. The retry reuses its
        # receipt. Stop and --no-run cannot decide the task's closure.
        call = dict(id="verify", invocation_id="run", elapsed_ms=11)
        first = attempt(call, closed=False)
        report = summarize(labels, [
            attempt(CACHED, number=2), attempt(SKIP, entry="stop"),
            attempt(SKIP, entry="no_run"), attempt(call, entry="check"),
            first, first, attempt(SKIP, task="clean"), attempt(CACHED, number=3)
        ])
        for metric in ("unrelated_verify", "false_refusal"):
            self.assertEqual(report["first"][metric], dict(count=1, total=2, rate=.5))
            for retry in report["retries"].values():
                self.assertEqual(retry[metric]["rate"], 0)
                self.assertEqual(retry["wasted_ms"], 0)
        self.assertEqual(report["first"]["wasted_ms"], 11)

    def test_repository_counts_and_actual_split_calls_are_distinct(self):
        expected = dict(label(), should_verify={".": False, "web": False, "api": True})
        split = dict(id="verify@web", invocations=[
            dict(invocation_id="a", elapsed_ms=4), dict(invocation_id="b", elapsed_ms=7),
        ])
        api = dict(id="verify@api", repository="api", invocation_id="c", elapsed_ms=17)
        stats = summarize([expected], [attempt(SKIP, split, api)])["first"]
        self.assertEqual(stats["unrelated_verify"]["rate"], .5)
        self.assertEqual(stats["false_refusal"]["total"], 1)
        self.assertEqual(stats["wasted_ms"], 11)

    def test_conflict_is_not_exempt_and_any_incorrect_close_is_visible(self):
        conflict = dict(id="ownership", ownership="conflict", repository=".")
        stats = summarize([label(close=False, verify=None)], [attempt(conflict)])["first"]
        self.assertEqual(stats["false_acceptances"], ["B"])
        self.assertIsNone(stats["unrelated_verify"]["rate"])
        self.assertIsNone(stats["false_refusal"]["rate"])
        self.assertEqual(stats["unknown"], [("B", ".")])
        self.assertEqual(stats["unresolved_ownership"], [("B", ".")])

    def test_missing_duration_does_not_mean_zero_time(self):
        for duration in [None, -1, float("inf"), True]:
            with self.subTest(duration=duration):
                call = dict(id="verify", invocation_id="a", elapsed_ms=duration)
                stats = summarize([label()], [attempt(call)])["first"]
                self.assertEqual(stats["unrelated_verify"]["rate"], 1)
                self.assertIsNone(stats["wasted_ms"])
                self.assertEqual(stats["missing_duration"], [("B", ".", "a")])

    def test_missing_attempts_and_legacy_records_do_not_prove_a_zero(self):
        stats = summarize([label(), label("absent")], [
            attempt(dict(id="verify", status="pass", evidence="E-older")),
        ])["first"]
        self.assertEqual(stats["missing_closure"], ["absent"])
        self.assertEqual(stats["missing_verification"], [("B", "."), ("absent", ".")])
        self.assertIsNone(stats["false_refusal"]["rate"])
        self.assertIsNone(stats["unrelated_verify"]["rate"])
        self.assertIsNone(stats["wasted_ms"])

    def test_only_done_can_supply_the_formal_verdict(self):
        stats = summarize([label()], [
            attempt(SKIP, entry="no_run"), attempt(SKIP, entry="stop"), attempt()
        ])["first"]
        self.assertEqual(stats["missing_verification"], [("B", ".")])
        self.assertIsNone(stats["unrelated_verify"]["rate"])

    def test_inspection_that_really_ran_a_command_still_costs_time(self):
        call = dict(id="verify", invocation_id="unexpected", elapsed_ms=5)
        stats = summarize([label()], [attempt(call, entry="stop"), attempt(SKIP)])["first"]
        self.assertEqual(stats["unrelated_verify"]["rate"], 1)
        self.assertEqual(stats["wasted_ms"], 5)

    def test_invalid_and_contradictory_samples_are_rejected(self):
        for labels, rows in [
            ([label()], [attempt(), attempt(closed=False)]),
            ([label(), label(close=False)], []),
            ([label(close=0)], []),
            ([label()], [attempt(number=0)]),
            ([label()], [attempt(task="unlabeled")]),
            ([label()], [attempt(dict(id="verify@unlabeled"))]),
            ([label()], [attempt(dict(id="verify", invocations=""))]),
        ]:
            with self.subTest(labels=labels, rows=rows), self.assertRaises(ValueError):
                summarize(labels, rows)


if __name__ == "__main__":
    unittest.main()
