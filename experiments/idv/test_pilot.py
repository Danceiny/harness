"""Public regression examples only. No blind answers live here."""
from copy import deepcopy
import json
from pathlib import Path
import unittest

from pilot import CONTRACT, digest, evaluate, sample


class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.good = sample(True)
        cls.bad = sample()
        cls.pins = (digest(CONTRACT), digest(cls.good["targets"]))

    def verdict(self, claim, now=1000):
        return evaluate(claim, CONTRACT, self.pins, now)

    def test_redeploy(self):
        bad = self.verdict(self.bad)
        self.assertEqual(bad["result"], "fail")
        self.assertEqual(bad["recheck"], ["api", "quote"])
        self.assertEqual(bad["checks"]["quote"]["result"], "insufficient")
        mixed = deepcopy(self.good)
        mixed["observations"][2] = self.bad["observations"][2]
        self.assertEqual(self.verdict(mixed)["recheck"], ["quote"])
        self.assertEqual(self.verdict(self.good)["result"], "pass")
        self.assertEqual(bad, self.verdict(self.bad))

    def test_scope(self):
        self.assertEqual(self.verdict(self.good, 1300)["result"], "pass")
        for now in [999, 1301]:
            self.assertEqual(self.verdict(self.good, now)["result"], "insufficient")
        for change in [dict(actor="builder"), dict(environment="other"),
                       dict(value=None), dict(source="runtime"), dict(evidence="")]:
            claim = deepcopy(self.good)
            claim["observations"][2].update(change)
            self.assertEqual(self.verdict(claim)["result"], "insufficient")
        claim = deepcopy(self.good)
        claim["observations"][2]["value"] = 201
        self.assertEqual(self.verdict(claim)["result"], "fail")
        claim["observations"].append(self.good["observations"][2])
        self.assertEqual(self.verdict(claim)["result"], "insufficient")
        claim.pop("observations")
        self.assertEqual(self.verdict(claim)["result"], "insufficient")

    def test_pins(self):
        for contract, expected in [(None, "unevaluated"), ({}, "insufficient")]:
            self.assertEqual(evaluate(self.good, contract, self.pins, 1000)["result"], expected)
        claim = deepcopy(self.good)
        claim["targets"]["web"] = "f" * 40
        self.assertEqual(self.verdict(claim)["result"], "insufficient")

    def test_plan(self):
        items = json.loads(Path(__file__).with_name("backlog.json").read_text())
        seen = set()
        for i, item in enumerate(items, 1):
            self.assertEqual(item["id"], f"V{i:02}")
            self.assertTrue(set(item["depends"]) <= seen)
            seen.add(item["id"])
        self.assertEqual(len(seen), 10)
        self.assertEqual(sum(i["days"] for i in items), 23)
