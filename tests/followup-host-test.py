#!/usr/bin/env python3
"""Synthetic controls for the observer checker. Never a host acceptance run."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("followup-host.py")
tool = runpy.run_path(str(SCRIPT))


def fixture():
    meta = dict(host="simulation", build="demo", model="stand-in", machine="test",
                workload="example", source="fixture", install="fresh", mode="local")
    origin = dict(session="A", question="q")
    second = dict(session="A", question="next")
    update = dict(origin, version="v2")
    events = [
        dict(event="submit", **origin),
        dict(event="snapshot", **origin, items=["one", "two", "three"], pending=True,
             observed_at="11:00 UTC", second_evidence="E2"),
        dict(event="ended", **origin),
        dict(event="ask_second", **second, parent="q"),
        dict(event="explain", **second, item="two", evidence="E2"),
        dict(event="switch", session="B"),
        dict(event="stored", **update),
        dict(event="accepted", **update),
        dict(event="displayed", **update, message="m1", resolved="two", remaining=2),
        dict(event="restart"),
        dict(event="replay", **update),
        dict(event="audit", **update, other_session="B", messages=["m1"], other_messages=[]),
    ]
    for index, event in enumerate(events):
        event.update(ms=index * 100, ref=f"fixture-{index}")
    samples = []
    for kind in tool["KINDS"]:
        for arm in ("off", "on"):
            latency = 1000 if arm == "off" else tool["LIMIT"].get(kind, 1100)
            samples.append(dict(event="sample", arm=arm, kind=kind, case="one", session="A",
                                visible_session="A", submit_ms=100, visible_ms=100 + latency,
                                verified_visible_ms=10000, outcome="ok", useful=True, ref="fixture",
                                message=f"{kind}-{arm}", tokens=12, repeat_queries=0, stale_uses=0,
                                hit=arm == "on" and kind != "initial"))
    return [meta, *events, *samples]


class Controls(unittest.TestCase):
    def test_boundary(self):
        result = tool["check"](fixture())
        self.assertEqual(result["failures"], [])
        self.assertEqual(result["metrics"]["initial"]["overhead_percent"], 10)
        self.assertEqual(result["metrics"]["dynamic"]["on"]["verified_p95_ms"], 9900)
        self.assertEqual(result["scenario"]["correction_ms"], 800)
        self.assertEqual(tool["p95"](list(range(20, 0, -1))), 19)

    def test_do_not_confuse_fixture_with_acceptance(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "trace.jsonl"
            path.write_text("".join(json.dumps(r) + "\n" for r in fixture()))
            proc = subprocess.run([sys.executable, str(SCRIPT), str(path)], capture_output=True)
            self.assertEqual(proc.returncode, 1)
            self.assertEqual(json.loads(proc.stdout)["source"], "fixture")

    def test_reject_bad_observations(self):
        for index, change in [(5, dict(item="three")), (5, dict(evidence="E3")),
                              (6, dict(session="A")), (9, dict(session="B")), (9, dict(question="next")),
                              (9, dict(version="v1")), (9, dict(ms=10)), (9, dict(remaining=3)),
                              (12, dict(other_messages=["m1"])), (12, dict(messages=["m1", "m1"])),
                              (-1, dict(useful=False)), (-1, dict(visible_session="B")),
                              (-1, dict(case="other")), (-1, dict(verified_visible_ms=1))]:
            rows = fixture()
            rows[index].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                tool["check"](rows)
        for index in (9, -1):
            rows = fixture()
            rows.pop(index)
            with self.assertRaises(ValueError):
                tool["check"](rows)

    def test_offline(self):
        rows = fixture()
        self.assertEqual(tool["check"](rows)["offline"], "unverified")
        changes = [
            dict(event="offline", remaining=3),
            dict(event="changed", remaining=2, item="two", evidence="E2"),
            dict(event="incident", incident="i"),
            dict(event="changed", remaining=0),
            dict(event="recovered", incident="i"),
            dict(event="reopen"),
            dict(event="summary", message="summary", observed_at="12:00 UTC", remaining=0, changes=2),
            dict(event="alert", message="alert", incident="i", recovered=True),
            dict(event="history", item="two", evidence="E2"),
            dict(event="audit", messages=["summary", "alert"]),
        ]
        for ms, event in enumerate(changes):
            rows.append(dict(event, ms=ms, scenario="offline", ref="fixture", session="A", question="q"))
        self.assertEqual(tool["check"](rows)["offline"]["recovery_ms"], 2)
        for index, change in [(-1, dict(messages=["summary"])), (-2, dict(evidence="other")),
                              (-3, dict(recovered=False)), (-4, dict(changes=1))]:
            original = rows[index]
            rows[index] = dict(original, **change)
            with self.assertRaises(ValueError):
                tool["check"](rows)
            rows[index] = original

    def test_cost_and_failure_reporting(self):
        rows = fixture()
        rows[14]["visible_ms"] += 1
        rows[16]["visible_ms"] += 1
        rows[-1]["outcome"] = "unconfirmed"
        rows[-3]["stale_uses"] = 1
        result = tool["check"](rows)
        self.assertEqual(len(result["failures"]), 4)
        self.assertEqual(result["metrics"]["dynamic"]["paired"], 0)
        self.assertNotIn("p95_ms", result["metrics"]["dynamic"]["off"])


if __name__ == "__main__":
    unittest.main()
