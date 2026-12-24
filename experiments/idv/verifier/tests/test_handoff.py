#!/usr/bin/env python3
"""V06 (#128) handoff tests. Run: python3 -B verifier/tests/test_handoff.py"""
from copy import deepcopy
import json
from pathlib import Path
import sys
import tempfile
import unittest

VERIFIER_DIR = Path(__file__).resolve().parent.parent
IDV_DIR = VERIFIER_DIR.parent
sys.path.insert(0, str(IDV_DIR))

import fixture  # noqa: E402
import handoff  # noqa: E402
from pilot import CONTRACT, digest, evaluate  # noqa: E402
from verifier import handoff_run  # noqa: E402

CLAIM = json.loads((IDV_DIR / "samples" / "claim-v2-pass.json").read_text())
MANIFEST = json.loads((IDV_DIR / "samples" / "manifest.json").read_text())
FROZEN_PIN = json.loads((VERIFIER_DIR / "frozen-contract.json").read_text())["pin"]


def pins_for(package):
    return {"contract": FROZEN_PIN, "manifest": digest(MANIFEST), "package": digest(package)}


def reseal(package):
    package["digests"] = {part: digest(package[part]) for part in handoff.PARTS}
    return package


class Handoff(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="idv-handoff-test-")
        self.addCleanup(scratch.cleanup)
        self.runtime = Path(scratch.name) / "runtime.json"
        self.deploy(MANIFEST["targets"])
        self.package = handoff.export(CLAIM, MANIFEST, CONTRACT, 1000, "end-a")
        self.pins = pins_for(self.package)

    def deploy(self, runtime):
        self.runtime.write_text(json.dumps(runtime))

    def replay(self, package=None, pins=None, executor="end-b", now=5000):
        return handoff.replay(package or self.package, pins or self.pins, now, executor,
                              self.runtime)

    def test_clean_replay_uses_only_fresh_observations(self):
        got = self.replay()
        self.assertEqual((got["result"], got["reason"]), ("pass", "fresh-observations"))
        self.assertEqual(got["report"]["at"], 5000)
        self.assertNotEqual(got["report"]["observations"], digest(CLAIM["observations"]))
        self.assertEqual(got["version_changes"], {})
        # The handed-over observations alone are too old to support anything at that time.
        old = evaluate(CLAIM, CONTRACT, (FROZEN_PIN, digest(MANIFEST)), 5000, manifest=MANIFEST)
        self.assertEqual(old["result"], "insufficient")

    def test_prior_verdict_has_no_influence(self):
        self.assertEqual(self.package["history"]["result"], "pass")
        self.runtime.unlink()
        # Even at the handoff instant, when the old observations are still in date.
        got = self.replay(now=1000)
        self.assertEqual((got["result"], got["reason"]), ("insufficient", "probe-unreachable"))
        self.assertEqual(got["history"], {"result": "pass", "at": 1000, "inherited": False})
        # A prior failure is not inherited either: the deployment was fixed since.
        old = json.loads((IDV_DIR / "samples" / "claim-v2-fail-wrong-api.json").read_text())
        package = handoff.export(old, MANIFEST, CONTRACT, 1000, "end-a")
        self.deploy(MANIFEST["targets"])
        got = self.replay(package, pins_for(package))
        self.assertEqual((got["history"]["result"], got["result"]), ("fail", "pass"))
        self.assertEqual(list(got["version_changes"]), ["api"])

    def test_unusable_runtime_is_never_a_pass(self):
        for text in ("", "not json", "{}", "[]", '{"web": "x"}'):
            self.runtime.write_text(text)
            self.assertEqual(self.replay()["reason"], "probe-unreachable", text)
            self.assertEqual(self.replay()["result"], "insufficient", text)

    def test_version_changed_since_handoff_is_detected(self):
        old = fixture.revisions()["api_old"]
        self.deploy(dict(MANIFEST["targets"], api=old))
        got = self.replay()
        self.assertEqual(got["result"], "fail")
        self.assertEqual(got["report"]["recheck"], ["api", "quote"])
        self.assertEqual(got["version_changes"],
                         {"api": {"at_handoff": MANIFEST["targets"]["api"], "now": old}})

    def test_tampered_or_swapped_package_is_refused(self):
        def refused(package, reason, pins=None):
            got = self.replay(package, pins)
            self.assertEqual((got["result"], got["reason"]), ("refused", reason))
            self.assertIsNone(got["report"])

        for part, key in (("contract", "version"), ("manifest", "pinned_at"),
                          ("claim", "builder"), ("history", "result")):
            package = deepcopy(self.package)
            package[part][key] = "changed"
            if part == "manifest":
                package["claim"]["manifest"] = package["manifest"]
            refused(package, "part-digest")
            # Digests recomputed by whoever changed it: the separately held pins refuse it.
            refused(reseal(package), "package-pin" if part in ("claim", "history")
                    else part + "-pin")
        # A changed contract stays refused even if the package pin was replaced with it.
        package = deepcopy(self.package)
        package["contract"]["required"]["quote"]["expected"] = 250
        refused(reseal(package), "contract-pin", pins_for(package))
        relabelled = deepcopy(self.package)
        relabelled["exporter"]["id"] = "end-c"
        refused(relabelled, "package-pin")
        refused(dict(self.package, note="extra"), "malformed")
        refused({"schema": handoff.SCHEMA}, "malformed")
        refused(self.package, "contract-pin", {"package": digest(self.package)})

    def test_without_a_second_executor_it_is_unverified(self):
        # None, the exporter itself, and the builder of the claim.
        for executor in (None, "end-a", CLAIM["builder"]):
            got = self.replay(executor=executor)
            self.assertEqual((got["result"], got["reason"]), ("unverified", "no-second-executor"))
            self.assertEqual([e["role"] for e in got["executors"]], ["exporter"])
            self.assertIsNone(got["report"])

    def test_executor_ids_are_compared_trimmed_and_case_folded(self):
        for executor in (" end-a ", "END-A", CLAIM["builder"].upper() + "\n"):
            self.assertEqual(self.replay(executor=executor)["reason"], "no-second-executor")

    def test_blank_executor_ids_are_refused(self):
        for blank in ("", " \t\n"):
            got = self.replay(executor=blank)
            self.assertEqual((got["result"], got["reason"]), ("refused", "blank-executor"))
            with self.assertRaises(ValueError):
                handoff.export(CLAIM, MANIFEST, CONTRACT, 1000, blank)
            package = deepcopy(self.package)
            package["exporter"]["id"] = blank
            self.assertEqual(self.replay(package, pins_for(package))["reason"], "malformed")

    def test_replay_before_the_handoff_is_refused(self):
        got = self.replay(now=999)
        self.assertEqual((got["result"], got["reason"]), ("refused", "before-handoff"))
        self.assertIsNone(got["report"])
        self.assertEqual(self.replay(now=1000)["result"], "pass")

    def test_python_processes_never_count_as_agent_tools(self):
        got = self.replay()
        self.assertEqual({e["kind"] for e in got["executors"]}, {"python-process"})
        self.assertEqual(got["cross_tool"]["status"], "unverified")

    def test_no_holdout_material_is_exported(self):
        cases = json.loads((VERIFIER_DIR / "holdout" / "cases.json").read_text())["cases"]
        for case in cases:
            package = handoff.export(case["claim"], case["manifest"], CONTRACT, case["now"], "end-a")
            text = json.dumps(package)
            for secret in (case["id"], case["note"], "answer-key", "failing_checks", "holdout"):
                self.assertNotIn(secret, text, case["id"])
            for extra in ({"id": case["id"]}, {"expected": {"result": "pass"}}):
                with self.assertRaises(ValueError):
                    handoff.export(dict(case["claim"], **extra), case["manifest"], CONTRACT,
                                   case["now"], "end-a")
        rows = [dict(CLAIM["observations"][0], note="answer")]
        with self.assertRaises(ValueError):
            handoff.export(dict(CLAIM, observations=rows), MANIFEST, CONTRACT, 1000, "end-a")

    def test_scenarios_match_the_recorded_results(self):
        recorded = json.loads(handoff_run.RESULTS.read_text())
        self.assertEqual(recorded["matched"], recorded["total"])
        self.assertEqual([row["id"] for row in recorded["scenarios"]],
                         list(handoff_run.SCENARIOS))
        for row in recorded["scenarios"]:
            self.assertEqual(handoff_run.run_scenario(row["id"]), row)
            self.assertEqual([name for name in row["receiver_files"] if "verifier" in name],
                             ["verifier/probe.py"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
