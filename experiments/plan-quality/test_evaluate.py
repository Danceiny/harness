"""Artificial responses exercise the evaluator, never the models."""
import copy
import io
import json
from pathlib import Path
import tempfile
import unittest
from contextlib import redirect_stdout

import evaluate as ev


class Trial(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name)
        self.public = json.loads(ev.PUBLIC.read_text())
        self.plan = copy.deepcopy(self.public)
        self.plan.update(phase="heldout", minimum_tasks=4, pilot="synthetic", executor="dummy",
                         codex="cli @a", claude="terminal @b",
                         cases=[dict(id=str(i), input=f"unseen {i}", answer="ok", change="reverse",
                                     stratum=str(i % 2), criteria=["edge", "other"], critical=["edge"])
                                for i in range(4)])
        self.rows = []
        for i in range(4):
            for arm in ev.ARMS:
                label = f"{i}-{arm}"
                self.rows.append(dict(id=str(i), arm=arm, repeat=1, attempt=1, status="ok",
                                      evidence=label, readers=[[label, True, 8 if arm == "grok" else 5]],
                                      first=True, accepted=True, hits=["edge", "other"], vetoes=[],
                                      overhead={name: 0 for name in ev.COSTS}))
                self.record(self.rows[-1])

    def record(self, row):
        entry = {k: row[k] for k in ("id", "arm", "repeat", "attempt", "status")}
        entry.update(commit=self.plan["commit"], executor=self.plan["executor"],
                     client=self.plan["reference" if row["arm"] == "grok" else row["arm"].split(".")[0]],
                     draft="draft", revision="revision", display="render", acceptance="run",
                     review="before and after", failure="log")
        (self.path / row["evidence"]).write_text(json.dumps(entry))

    def score(self):
        return ev.score(self.plan, self.rows, self.path)

    def row(self, i, arm):
        return next(r for r in self.rows if r["arm"] == arm and r["id"] == str(i))

    def test_calibration_and_empty_run_never_pass(self):
        self.assertEqual(len(ev.freeze(self.public)["slots"]), 12 * len(ev.ARMS))
        self.assertFalse(ev.score(self.public, [], self.path)["expand"])
        self.assertFalse(ev.score(self.plan, [], self.path)["expand"])

    def test_changed_protocol_and_renamed_public_prompt_rejected(self):
        pin = ev.freeze(self.plan)["pin"]
        self.plan["timeout_seconds"] += 1
        protocol = self.path / "plan.json"
        protocol.write_text(json.dumps(self.plan))
        with self.assertRaisesRegex(ValueError, "pin"):
            ev.main(["score", str(protocol), pin, "absent"])
        self.plan["cases"][0]["input"] = "  " + self.public["cases"][0]["input"].upper()
        with self.assertRaises(ValueError):
            ev.freeze(self.plan)

    def test_cli_two_hosts_same_reference(self):
        p = self.path / "plan.json"
        p.write_text(json.dumps(self.plan))
        r = self.path / "rows.jsonl"
        r.write_text("".join(json.dumps(row) + "\n" for row in self.rows))
        out = io.StringIO()
        with redirect_stdout(out):
            ev.main(["score", str(p), ev.freeze(self.plan)["pin"], str(r)])
        result = json.loads(out.getvalue())
        self.assertTrue(result["expand"])
        self.assertEqual(result["codex"]["change"]["seconds"]["ci95"], [3, 3])
        self.assertEqual(result["claude"]["change"], result["codex"]["change"])

    def test_no_compensation_between_hosts_and_penalize_failures(self):
        for i in range(4):
            r = self.row(i, "claude.full")
            r.update(status="timeout", readers=[])
            self.record(r)
        result = self.score()
        self.assertEqual(result["codex"]["verdict"], "pass")
        self.assertEqual(result["claude"]["verdict"], "fail")
        self.assertEqual(result["claude"]["change"]["seconds"]["mean"], 8 - 90)
        self.assertEqual(result["claude"]["change"]["handoff"]["mean"], -1)
        self.assertFalse(result["expand"])

    def test_critical_omission_or_stale_evidence_veto(self):
        self.row(0, "claude.full")["hits"] = ["other"]
        self.row(2, "codex.full")["vetoes"] = ["stale"]
        result = self.score()
        for host in ev.HOSTS:
            self.assertEqual(result[host]["verdict"], "fail")

    def test_missing_reference_duplicate_readers_and_extra_rows(self):
        self.rows.remove(self.row(0, "grok"))
        self.assertEqual(self.score()["codex"]["verdict"], "insufficient")
        self.rows.append(self.rows[0])
        with self.assertRaises(ValueError):
            self.score()
        self.rows.pop()
        self.row(0, "claude.full")["readers"] = self.row(0, "codex.full")["readers"]
        with self.assertRaises(ValueError):
            self.score()

    def test_retry_preserves_failures_and_cannot_replace_success(self):
        original = self.row(1, "grok")
        retry = dict(original, attempt=2, evidence="retry")
        self.record(retry)
        self.rows.append(retry)
        self.plan["reference_retries"] = 1
        with self.assertRaises(ValueError):
            self.score()
        original.update(status="no_output", readers=[])
        self.record(original)
        self.assertTrue(self.score()["expand"])

    def test_intervals_and_ties(self):
        for i in range(4):
            self.row(i, "codex.full")["readers"][0][-1] = 8
            self.row(i, "claude.full")["readers"][0][-1] = 4 if i < 2 else 12
        result = self.score()
        self.assertEqual(result["codex"]["verdict"], "fixed_set_tie")
        self.assertEqual(result["claude"]["verdict"], "insufficient")
        self.assertFalse(result["expand"])

    def test_heldout_minimum_and_unmatched_trace(self):
        self.plan["minimum_tasks"] = 5
        self.assertEqual(self.score()["codex"]["verdict"], "insufficient")
        self.plan["executor"] = "other"
        with self.assertRaisesRegex(ValueError, "executor"):
            self.score()

    def test_bad_answer_penalty_and_fresh_handoff(self):
        for i in range(4):
            r = self.row(i, "codex.full")
            r["readers"][0][1] = False
            r["first"] = False
        metrics = self.score()["arms"]["codex.full"]
        self.assertEqual(metrics["seconds"], 90)
        self.assertIsNone(metrics["correct_seconds"])
        self.assertEqual(metrics["handoff"], 0)

    def test_missing_evidence_and_bad_times(self):
        r = self.row(1, "grok")
        r["readers"][0][-1] = float("nan")
        with self.assertRaises(ValueError):
            self.score()
        r["readers"][0][-1] = 1
        r["evidence"] = "../outside"
        with self.assertRaises(ValueError):
            self.score()


if __name__ == "__main__":
    unittest.main()
