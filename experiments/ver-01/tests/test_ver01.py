#!/usr/bin/env python3
"""VER-01 (#157) tests: attribution of false accepts, false rejects and non-verifier feedback to
verifier rule versions, dedupe of repeated feedback, reproduction cases, per-version metrics with
explicit denominators and unknowns kept, and the read-only IDV adapter.

Run: python3 -B experiments/ver-01/tests/test_ver01.py
Prints `ok - <name>` lines and a final `ver01 tests: N/N passed` summary.
Standard library only (Python 3.9+); no wall clock, no network, never the real home.
"""
from __future__ import annotations

import copy
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from attribution import (  # noqa: E402
    ADJUDICATED, ATTRIBUTED_RULES, CLASSES, DECISIVE_VERDICTS, NON_ERRORS, UNATTRIBUTED_RULES,
    VERIFIER_ERRORS, assert_attribution_report, attribute, classify, link_and_dedupe,
)
from common import content_digest, normalize_content, read_json, sha256_json, write_json_atomic  # noqa: E402
import idv_adapter  # noqa: E402
from repro_cases import REQUIRED_KINDS, reproduce, repro_problems  # noqa: E402
import stream as synthetic  # noqa: E402


def feedback(fid="F-1", item="item-a", version="rules-v1", source="production_feedback",
             direction="accepted_wrong", evidence=(("EV-1", "production_trace", True),),
             content="The delivery is wrong", at="2026-12-20T00:00:00Z", claim=None):
    claim = claim if claim is not None else ({"reported": direction} if source != "independent_verdict"
                                             else {"reverdict": direction})
    return {
        "feedback_id": fid, "source": source, "item_id": item, "verifier_version": version,
        "at": at, "content": content, "claim": claim,
        "evidence": [{"evidence_id": e, "kind": kind, "usable": usable} for e, kind, usable in evidence],
    }


def verification(vid="V-1", item="item-a", version="rules-v1", verdict="pass", contract="c1",
                 evidence=("EV-1",), cost=None, escalated=None, recheck=None):
    return {
        "verification_id": vid, "item_id": item, "verifier_version": version, "verdict": verdict,
        "contract_version": contract, "evidence": list(evidence), "cost": cost,
        "escalated": escalated, "recheck": recheck,
    }


def tiny(feedbacks, verifications=None, items=None, versions=("rules-v1",)):
    """A minimal valid stream: one item, one verification unless given."""
    return {
        "schema": "ver01.stream/v1", "seed": None, "versions": list(versions),
        "items": items if items is not None else [{"item_id": "item-a", "contract_version": "c1"}],
        "verifications": verifications if verifications is not None else [verification()],
        "feedbacks": list(feedbacks),
    }


def one(feedback_row, ver=None, items=None, versions=("rules-v1",)):
    s = tiny([feedback_row], verifications=[ver] if ver is not None else None, items=items, versions=versions)
    return attribute(s)["decisions"][0]


class ClassificationTest(unittest.TestCase):
    def test_false_accept_when_verdict_pass_and_usable_evidence_says_wrong(self):
        d = one(feedback(direction="accepted_wrong"))
        self.assertEqual(d["classification"], "false_accept")
        self.assertTrue(d["verifier_error"])
        self.assertTrue(d["counts_in_error_rate"])
        self.assertEqual(d["basis"]["rule"], "R-FALSE-ACCEPT")

    def test_false_accept_from_an_independent_reverdict(self):
        d = one(feedback(source="independent_verdict", direction="fail",
                         evidence=(("EV-1", "independent_probe", True),)))
        self.assertEqual(d["classification"], "false_accept")
        self.assertTrue(d["verifier_error"])

    def test_false_reject_when_verdict_fail_and_usable_evidence_says_right(self):
        d = one(feedback(source="user_correction", direction="rejected_wrong"),
                ver=verification(verdict="fail", evidence=("EV-2",)))
        self.assertEqual(d["classification"], "false_reject")
        self.assertTrue(d["verifier_error"])
        self.assertEqual(d["basis"]["rule"], "R-FALSE-REJECT")

    def test_false_reject_from_an_independent_reverdict(self):
        d = one(feedback(source="independent_verdict", direction="pass",
                         evidence=(("EV-1", "independent_probe", True),)),
                ver=verification(verdict="fail"))
        self.assertEqual(d["classification"], "false_reject")
        self.assertTrue(d["verifier_error"])

    def test_missing_evidence_is_never_a_verifier_error(self):
        d = one(feedback(direction="needs_evidence", evidence=()))
        self.assertEqual(d["classification"], "missing_evidence")
        self.assertFalse(d["verifier_error"])
        self.assertFalse(d["counts_as_verifier_error"])
        self.assertIn(d["classification"], NON_ERRORS)
        self.assertNotIn(d["classification"], VERIFIER_ERRORS)

    def test_requirement_change_is_never_a_verifier_error(self):
        d = one(feedback(direction="requirement_changed", evidence=(("EV-1", "contract_amendment", True),)),
                ver=verification(contract="c1"),
                items=[{"item_id": "item-a", "contract_version": "c2"}])
        self.assertEqual(d["classification"], "requirement_change")
        self.assertFalse(d["verifier_error"])
        self.assertFalse(d["counts_as_verifier_error"])
        self.assertEqual(d["basis"]["rule"], "R-REQ-CHANGE")

    def test_missing_evidence_wins_over_a_wrong_claim_when_no_usable_evidence(self):
        d = one(feedback(direction="accepted_wrong", evidence=()))
        self.assertEqual(d["classification"], "missing_evidence")
        self.assertEqual(d["basis"]["rule"], "R-MISSING-EVIDENCE-NO-EVIDENCE")
        self.assertFalse(d["verifier_error"])

    def test_only_unusable_evidence_counts_as_missing_evidence(self):
        d = one(feedback(direction="accepted_wrong",
                         evidence=(("EV-1", "self_report", False), ("EV-2", "screenshot", False))))
        self.assertEqual(d["classification"], "missing_evidence")
        self.assertEqual(d["basis"]["usable_evidence"], [])
        self.assertEqual(d["basis"]["unusable_evidence"], ["EV-1", "EV-2"])

    def test_requirement_change_wins_over_error_even_with_usable_evidence(self):
        # A contract change explains a mismatch; it is not the verifier's mistake.
        d = one(feedback(direction="accepted_wrong", evidence=(("EV-1", "production_trace", True),)),
                items=[{"item_id": "item-a", "contract_version": "c2"}])
        self.assertEqual(d["classification"], "requirement_change")
        self.assertFalse(d["verifier_error"])
        self.assertEqual(d["basis"]["contract_at_verdict"], "c1")
        self.assertEqual(d["basis"]["contract_now"], "c2")

    def test_a_verifier_with_no_decisive_verdict_is_missing_evidence_not_false_accept(self):
        d = one(feedback(direction="accepted_wrong"), ver=verification(verdict="insufficient"))
        self.assertEqual(d["classification"], "missing_evidence")
        self.assertEqual(d["basis"]["rule"], "R-MISSING-EVIDENCE-NO-VERDICT")
        self.assertFalse(d["verifier_error"])
        # A decisive fail that agrees with the "wrong" claim is not an error either: unknown-agrees.
        agree = one(feedback(direction="accepted_wrong"), ver=verification(verdict="fail"))
        self.assertEqual(agree["classification"], "unknown")
        self.assertEqual(agree["basis"]["rule"], "R-UNKNOWN-AGREES")
        self.assertFalse(agree["verifier_error"])

    def test_feedback_agreeing_with_the_verdict_is_unknown_not_an_error(self):
        for direction, verdict in (("accepted_wrong", "fail"), ("rejected_wrong", "pass")):
            with self.subTest(direction=direction, verdict=verdict):
                d = one(feedback(direction=direction), ver=verification(verdict=verdict))
                self.assertEqual(d["classification"], "unknown")
                self.assertEqual(d["basis"]["rule"], "R-UNKNOWN-AGREES")
                self.assertFalse(d["counts_in_error_rate"])

    def test_feedback_with_no_claim_is_unknown(self):
        d = one(feedback(direction="unknown", claim={"reported": "unknown"}))
        self.assertEqual(d["classification"], "unknown")
        self.assertEqual(d["basis"]["rule"], "R-UNKNOWN-CLAIM")
        self.assertFalse(d["counts_in_error_rate"])

    def test_unknown_item_and_unknown_version_are_kept_unattributed(self):
        item = one(feedback(item="item-zzz"))
        self.assertEqual(item["classification"], "unknown")
        self.assertEqual(item["basis"]["rule"], "R-UNKNOWN-ITEM")
        version = one(feedback(version="rules-v0"))
        self.assertEqual(version["classification"], "unknown")
        self.assertEqual(version["basis"]["rule"], "R-UNKNOWN-VERSION")
        for d in (item, version):
            self.assertFalse(d["counts_in_error_rate"])
            self.assertIn(d["basis"]["rule"], UNATTRIBUTED_RULES)

    def test_no_verification_record_is_unattributed_not_a_false_accept(self):
        s = tiny([feedback()], verifications=[])
        d = attribute(s)["decisions"][0]
        self.assertEqual(d["classification"], "unknown")
        self.assertEqual(d["basis"]["rule"], "R-UNKNOWN-NO-VERIFICATION")
        self.assertEqual(attribute(s)["overall"]["unattributed"], 1)

    def test_every_decision_keeps_rule_probation_and_basis(self):
        s = synthetic.generate(1)
        report = attribute(s)
        for d in report["decisions"]:
            basis = d["basis"]
            self.assertTrue(basis.get("rule"))
            self.assertTrue(basis.get("explanation"))
            self.assertIn("item_id", basis)
            self.assertIn("verifier_version", basis)
            self.assertIn("verifier_verdict", basis)
            self.assertIn("contract_at_verdict", basis)
            self.assertIn("contract_now", basis)
            self.assertIn("usable_evidence", basis)
            self.assertIn("unusable_evidence", basis)
            self.assertEqual(basis["item_id"], d["item_id"])
            self.assertEqual(basis["verifier_version"], d["verifier_version"])

    def test_decisions_are_linked_to_item_version_and_evidence(self):
        s = synthetic.generate(1)
        report = attribute(s)
        by_id = {d["feedback_id"]: d for d in report["decisions"]}
        self.assertEqual(by_id["F-001"]["item_id"], "item-001")
        self.assertEqual(by_id["F-001"]["verifier_version"], "rules-v1")
        self.assertEqual(by_id["F-001"]["basis"]["usable_evidence"], ["EV-001"])
        self.assertEqual(by_id["F-001"]["basis"]["verifier_verdict"], "pass")


class DedupeTest(unittest.TestCase):
    def test_dedupe_merges_same_item_version_and_content(self):
        rows = [feedback(fid="F-1", content="Wrong quote on checkout"),
                feedback(fid="F-2", content="Wrong quote on checkout"),
                feedback(fid="F-3", content="Wrong quote on checkout")]
        unique, groups = link_and_dedupe(tiny(rows))
        self.assertEqual(len(unique), 1)
        self.assertEqual(unique[0]["feedback_id"], "F-1")
        self.assertEqual(groups[0]["copies"], 3)
        self.assertEqual(groups[0]["duplicate_feedback_ids"], ["F-2", "F-3"])

    def test_dedupe_normalizes_case_whitespace_and_punctuation(self):
        text = "Customer report: checkout total is 0 CNY."
        variant = "  customer   REPORT: checkout total is 0 cny。 "
        self.assertEqual(normalize_content(text), normalize_content(variant))
        self.assertEqual(content_digest(text), content_digest(variant))
        rows = [feedback(fid="F-1", content=text), feedback(fid="F-2", content=variant)]
        unique, groups = link_and_dedupe(tiny(rows))
        self.assertEqual(len(unique), 1)
        self.assertEqual(groups[0]["copies"], 2)

    def test_dedupe_does_not_merge_across_versions(self):
        rows = [feedback(fid="F-1", version="rules-v1", content="same"),
                feedback(fid="F-2", version="rules-v2", content="same")]
        s = tiny(rows, verifications=[verification(version="rules-v1"), verification(vid="V-2", version="rules-v2")],
                 versions=("rules-v1", "rules-v2"))
        unique, _groups = link_and_dedupe(s)
        self.assertEqual(len(unique), 2)

    def test_dedupe_does_not_merge_across_items(self):
        rows = [feedback(fid="F-1", item="item-a", content="same"),
                feedback(fid="F-2", item="item-b", content="same")]
        s = tiny(rows, verifications=[verification(item="item-a"), verification(vid="V-2", item="item-b")],
                 items=[{"item_id": "item-a", "contract_version": "c1"},
                        {"item_id": "item-b", "contract_version": "c1"}])
        unique, _groups = link_and_dedupe(s)
        self.assertEqual(len(unique), 2)

    def test_dedupe_does_not_merge_different_wording(self):
        # Documented limit: wording is not paraphrased; only whitespace/case/punctuation is normalised.
        rows = [feedback(fid="F-1", content="The quote is wrong"),
                feedback(fid="F-2", content="The price is incorrect")]
        unique, _groups = link_and_dedupe(tiny(rows))
        self.assertEqual(len(unique), 2)

    def test_dedupe_keeps_canonical_first_copy_and_all_sources(self):
        rows = [feedback(fid="F-2", source="production_feedback", content="same",
                         at="2026-12-20T00:05:00Z"),
                feedback(fid="F-1", source="user_correction", content="same",
                         at="2026-12-20T00:01:00Z"),
                feedback(fid="F-3", source="independent_verdict", direction="fail",
                         content="same", at="2026-12-20T00:09:00Z")]
        unique, groups = link_and_dedupe(tiny(rows))
        self.assertEqual(unique[0]["feedback_id"], "F-1")
        self.assertEqual(groups[0]["duplicate_feedback_ids"], ["F-2", "F-3"])
        self.assertEqual(groups[0]["sources"], ["independent_verdict", "production_feedback", "user_correction"])

    def test_duplicate_copy_does_not_change_classification_or_rates(self):
        base = tiny([feedback(fid="F-1", content="same")])
        with_copy = tiny([feedback(fid="F-1", content="same"),
                          feedback(fid="F-2", content="same", at="2026-12-20T00:10:00Z")])
        a, b = attribute(base), attribute(with_copy)
        self.assertEqual(a["decisions"], b["decisions"])
        self.assertEqual(a["overall"]["class_counts"], b["overall"]["class_counts"])
        self.assertEqual(a["overall"]["error_rate"], b["overall"]["error_rate"])
        self.assertEqual(b["overall"]["feedback_raw"], 2)
        self.assertEqual(b["overall"]["feedback_deduped"], 1)
        self.assertEqual(b["overall"]["duplicates_removed"], 1)

    def test_stream_duplicates_are_all_removed_by_dedupe(self):
        s = synthetic.generate(1)
        report = attribute(s)
        raw = len(s["feedbacks"])
        self.assertGreater(report["overall"]["duplicates_removed"], 0)
        self.assertEqual(report["overall"]["feedback_raw"], raw)
        self.assertEqual(report["overall"]["feedback_deduped"], len(report["decisions"]))
        for group in report["dedupe"]:
            self.assertEqual(group["copies"], 1 + len(group["duplicate_feedback_ids"]))
            self.assertGreaterEqual(group["copies"], 1)
        self.assertEqual(sum(group["copies"] for group in report["dedupe"]), raw)
        self.assertEqual(sum(len(group["duplicate_feedback_ids"]) for group in report["dedupe"]),
                         report["overall"]["duplicates_removed"])
        self.assertEqual(len(report["decisions"]), len(report["dedupe"]))


class ReproductionTest(unittest.TestCase):
    def setUp(self):
        self.stream = synthetic.generate(1)
        self.report = attribute(self.stream)
        self.cases = reproduce(self.stream, self.report)
        self.by_kind = {case["kind"]: case for case in self.cases}

    def test_reproduction_case_exists_for_each_of_the_four_kinds(self):
        for kind in REQUIRED_KINDS:
            self.assertIn(kind, self.by_kind, "no reproduction case for %s" % kind)
            self.assertEqual(self.by_kind[kind]["case_id"], "repro-%s" % kind)

    def test_each_reproduction_case_reproduces_when_run_back(self):
        self.assertEqual(repro_problems(self.cases), [])
        for case in self.cases:
            self.assertTrue(case["reproduced"], case["case_id"])
            self.assertEqual(case["observed"]["classification"], case["kind"])
            self.assertEqual(case["observed"]["rule"], case["expected_rule"])

    def test_reproduction_cases_record_input_digest_basis_and_observed(self):
        for case in self.cases:
            self.assertEqual(case["schema"], "ver01.repro/v1")
            self.assertEqual(len(case["input_sha256"]), 64)
            self.assertEqual(case["input_sha256"], sha256_json(case["input"]))
            self.assertEqual(case["basis"]["rule"], case["expected_rule"])
            self.assertEqual(case["evidence"], case["basis"]["usable_evidence"])
            if case["kind"] in ("false_accept", "false_reject", "requirement_change"):
                self.assertTrue(case["evidence"], case["case_id"])
                self.assertEqual(case["basis"]["claimed_direction"] in ("wrong", "right", "requirement_changed"), True)
            self.assertEqual(case["input"]["schema"], "ver01.stream/v1")
            self.assertEqual(len(case["input"]["items"]), 1)
            self.assertEqual(len(case["input"]["verifications"]), 1)
            self.assertGreaterEqual(len(case["input"]["feedbacks"]), 1)

    def test_non_error_reproduction_cases_say_not_a_verifier_error(self):
        for kind in ("missing_evidence", "requirement_change"):
            case = self.by_kind[kind]
            self.assertFalse(case["expected_verifier_error"])
            self.assertFalse(case["observed"]["verifier_error"])
            self.assertFalse(case["expected_counts_as_verifier_error"])
        for kind in ("false_accept", "false_reject"):
            case = self.by_kind[kind]
            self.assertTrue(case["expected_verifier_error"])
            self.assertTrue(case["observed"]["verifier_error"])

    def test_reproduction_cases_cover_the_four_kinds_first(self):
        self.assertEqual([case["kind"] for case in self.cases[:4]], list(REQUIRED_KINDS))

    def test_unknown_reproduction_case_is_kept_when_present(self):
        self.assertIn("unknown", self.by_kind)
        self.assertFalse(self.by_kind["unknown"]["expected_verifier_error"])
        self.assertTrue(self.by_kind["unknown"]["reproduced"])

    def test_repro_problems_catches_a_missing_kind(self):
        only = [case for case in self.cases if case["kind"] != "false_reject"]
        problems = repro_problems(only)
        self.assertTrue(any("false_reject" in problem for problem in problems), problems)

    def test_repro_problems_catches_a_non_reproduced_case(self):
        broken = copy.deepcopy(self.cases)
        broken[0]["observed"]["classification"] = "unknown"
        broken[0]["reproduced"] = False
        self.assertTrue(repro_problems(broken))


class MetricsTest(unittest.TestCase):
    def setUp(self):
        self.stream = synthetic.generate(1)
        self.report = attribute(self.stream)

    def test_per_version_error_rate_has_explicit_numerator_and_denominator(self):
        for version, m in self.report["versions"].items():
            counts = m["feedback"]["counts"]
            rate = m["error_rate"]
            self.assertEqual(rate["numerator"], counts["false_accept"] + counts["false_reject"])
            self.assertEqual(rate["denominator"], sum(counts[name] for name in ADJUDICATED))
            self.assertEqual(rate["unit"], "deduped feedback")
            self.assertTrue(rate["definition"])
            if rate["denominator"] > 0:
                self.assertAlmostEqual(rate["value"], round(rate["numerator"] / rate["denominator"], 6), places=6)
            else:
                self.assertIsNone(rate["value"])

    def test_error_rate_value_is_null_when_denominator_zero_never_zero(self):
        s = tiny([], verifications=[verification()])
        m = attribute(s)["versions"]["rules-v1"]
        self.assertEqual(m["error_rate"]["numerator"], 0)
        self.assertEqual(m["error_rate"]["denominator"], 0)
        self.assertIsNone(m["error_rate"]["value"])
        self.assertIsNone(m["false_accept_rate"]["value"])
        self.assertIsNone(m["false_reject_rate"]["value"])
        self.assertIsNone(m["reverification_agreement"]["value"])
        self.assertIsNone(m["human_escalation_rate"]["value"])

    def test_false_accept_and_false_reject_rates_have_explicit_denominators(self):
        m = self.report["versions"]["rules-v1"]
        # rules-v1: F-001 pass->false_accept, F-002 pass->false_accept, F-003 fail->false_reject,
        # F-004 pass->missing_evidence, F-005 pass->requirement_change.
        self.assertEqual((m["false_accept_rate"]["numerator"], m["false_accept_rate"]["denominator"]), (2, 4))
        self.assertEqual((m["false_reject_rate"]["numerator"], m["false_reject_rate"]["denominator"]), (1, 1))
        for key in ("false_accept_rate", "false_reject_rate"):
            self.assertEqual(m[key]["unit"], "deduped feedback")
            self.assertTrue(m[key]["definition"])

    def test_missing_evidence_and_requirement_change_raise_error_rate_denominator_not_numerator(self):
        missing = attribute(tiny([feedback(fid="F-1", direction="needs_evidence", evidence=())]))
        changed = attribute(tiny(
            [feedback(fid="F-2", direction="requirement_changed", evidence=(("EV-1", "contract_amendment", True),))],
            items=[{"item_id": "item-a", "contract_version": "c2"}]))
        non_errors = 0
        for report, expected_class in ((missing, "missing_evidence"), (changed, "requirement_change")):
            m = report["versions"]["rules-v1"]
            self.assertEqual(m["feedback"]["counts"][expected_class], 1)
            self.assertEqual(m["error_rate"]["numerator"], 0)
            self.assertEqual(m["error_rate"]["denominator"], 1)
            self.assertEqual(m["error_rate"]["value"], 0.0)
            self.assertEqual(report["overall"]["verifier_errors"], 0)
            self.assertEqual(report["overall"]["non_errors"], 1)
            non_errors += report["overall"]["non_errors"]
        self.assertEqual(non_errors, 2)

    def test_reverification_agreement_keeps_unknown_rechecks_out_of_denominator(self):
        m = self.report["versions"]["rules-v3"]
        agreement = m["reverification_agreement"]
        # item-017 and item-018 have recheck=null.
        self.assertEqual(agreement["compared"], 4)
        self.assertEqual(agreement["agreed"], 3)
        self.assertEqual(agreement["value"], 0.75)
        self.assertEqual(sorted(agreement["unknown_rechecks"]), ["V-017", "V-018"])
        self.assertEqual(agreement["unknown_recheck_count"], 2)
        self.assertEqual(len(agreement["disagreements"]), 1)
        self.assertEqual(agreement["disagreements"][0]["verification_id"], "V-013")

    def test_reverification_disagreements_are_listed(self):
        m = self.report["versions"]["rules-v1"]
        agreement = m["reverification_agreement"]
        self.assertEqual((agreement["agreed"], agreement["compared"]), (3, 5))
        self.assertEqual([d["verification_id"] for d in agreement["disagreements"]], ["V-002", "V-003"])
        for disagreement in agreement["disagreements"]:
            self.assertNotEqual(disagreement["verdict"], disagreement["recheck"])

    def test_cost_sums_only_known_values_and_lists_unknown_never_zero(self):
        m = self.report["versions"]["rules-v3"]
        tokens = m["cost"]["tokens"]
        self.assertEqual(tokens["n_known"] + tokens["n_unknown"], m["verifications"])
        self.assertEqual(tokens["n_unknown"], 1)
        self.assertEqual(tokens["unknown_verification_ids"], ["V-017"])
        self.assertIsNotNone(tokens["sum"])
        self.assertEqual(tokens["sum"], round(tokens["mean"] * tokens["n_known"], 6))
        # item-017 has no cost record at all: it is unknown, not a verification that cost 0.
        self.assertEqual(m["unknown"]["cost_unknown_verification_ids"], ["V-017"])

    def test_cost_is_null_when_no_value_is_known(self):
        s = tiny([feedback()], verifications=[verification(cost=None)])
        cost = attribute(s)["versions"]["rules-v1"]["cost"]
        for field in ("tokens", "usd", "human_minutes"):
            self.assertIsNone(cost[field]["sum"])
            self.assertIsNone(cost[field]["mean"])
            self.assertEqual(cost[field]["n_known"], 0)
            self.assertEqual(cost[field]["n_unknown"], 1)
            self.assertEqual(cost[field]["unknown_verification_ids"], ["V-1"])

    def test_human_escalation_rate_keeps_unknown_answers_out_and_listed(self):
        m = self.report["versions"]["rules-v2"]
        esc = m["human_escalation_rate"]
        self.assertEqual(esc["answered"], 5)
        self.assertEqual(esc["escalated"], 1)
        self.assertEqual(esc["value"], 0.2)
        self.assertEqual(esc["unknown_escalations"], ["V-008"])
        self.assertEqual(esc["unknown_escalation_count"], 1)

    def test_human_escalation_rate_is_null_when_nobody_answered(self):
        s = tiny([feedback()], verifications=[verification(escalated=None)])
        esc = attribute(s)["versions"]["rules-v1"]["human_escalation_rate"]
        self.assertEqual(esc["answered"], 0)
        self.assertIsNone(esc["value"])
        self.assertEqual(esc["unknown_escalations"], ["V-1"])

    def test_unknown_recheck_and_escalation_lists_names(self):
        s = tiny([feedback()], verifications=[verification(escalated=None, recheck=None)])
        m = attribute(s)["versions"]["rules-v1"]
        self.assertEqual(m["unknown"]["recheck_verification_ids"], ["V-1"])
        self.assertEqual(m["unknown"]["escalation_verification_ids"], ["V-1"])

    def test_class_counts_sum_to_deduped_feedback(self):
        overall = self.report["overall"]
        self.assertEqual(sum(overall["class_counts"][name] for name in CLASSES), overall["feedback_deduped"])
        self.assertEqual(overall["verifier_errors"],
                         overall["class_counts"]["false_accept"] + overall["class_counts"]["false_reject"])
        self.assertEqual(overall["non_errors"],
                         overall["class_counts"]["missing_evidence"] + overall["class_counts"]["requirement_change"])
        linked_unknown = sum(1 for d in self.report["decisions"]
                             if d["classification"] == "unknown" and d["basis"]["rule"] not in UNATTRIBUTED_RULES)
        self.assertEqual(overall["unknown_feedback"], linked_unknown + overall["unattributed"])
        self.assertEqual(overall["unattributed"], 2)

    def test_non_errors_are_not_in_verifier_error_count(self):
        overall = self.report["overall"]
        self.assertEqual(overall["class_counts"], {
            "false_accept": 4, "false_reject": 2, "missing_evidence": 5,
            "requirement_change": 3, "unknown": 3,
        })
        self.assertEqual(overall["verifier_errors"], 6)
        self.assertEqual(overall["non_errors"], 8)
        self.assertEqual(overall["feedback_deduped"], 17)
        self.assertEqual(overall["duplicates_removed"], 8)

    def test_unattributed_feedback_is_not_in_any_version_denominator(self):
        for version, m in self.report["versions"].items():
            self.assertEqual(m["error_rate"]["denominator"], sum(m["feedback"]["counts"][n] for n in ADJUDICATED))
            self.assertTrue(set(m["feedback"]["ids"]["false_accept"]).isdisjoint(m["feedback"]["unattributed_ids"]))
        self.assertEqual(self.report["versions"]["rules-v3"]["feedback"]["unattributed_deduped"], 1)
        self.assertEqual([d["feedback_id"] for d in self.report["unattributed"]], ["F-016", "F-017"])

    def test_report_invariants_hold_for_every_fixed_seed(self):
        protocol = read_json(ROOT / "protocol.json")
        for seed in protocol["seeds"]:
            report = attribute(synthetic.generate(seed))
            self.assertEqual(assert_attribution_report(report), [], "seed %s" % seed)
            self.assertEqual(report["overall"]["class_counts"],
                             {"false_accept": 4, "false_reject": 2, "missing_evidence": 5,
                              "requirement_change": 3, "unknown": 3}, "seed %s" % seed)


class StreamTest(unittest.TestCase):
    def test_same_seed_gives_byte_identical_stream_and_report(self):
        a, b = synthetic.generate(1), synthetic.generate(1)
        self.assertEqual(a, b)
        self.assertEqual(sha256_json(a), sha256_json(b))
        self.assertEqual(attribute(a), attribute(b))

    def test_different_seed_moves_raw_feedback_not_deduped_or_classes(self):
        protocol = read_json(ROOT / "protocol.json")
        raw = {seed: len(synthetic.generate(seed)["feedbacks"]) for seed in protocol["seeds"]}
        self.assertGreater(len(set(raw.values())), 1, "seeds must change the raw duplicate count")
        for seed in protocol["seeds"]:
            overall = attribute(synthetic.generate(seed))["overall"]
            self.assertEqual(overall["feedback_deduped"], 17, "seed %s" % seed)
            self.assertEqual(overall["class_counts"]["false_accept"], 4)
            self.assertEqual(overall["class_counts"]["false_reject"], 2)
            self.assertEqual(overall["class_counts"]["missing_evidence"], 5)
            self.assertEqual(overall["class_counts"]["requirement_change"], 3)

    def test_stream_contains_all_four_kinds_and_duplicates_on_default_seed(self):
        s = synthetic.generate(1)
        report = attribute(s)
        for kind in REQUIRED_KINDS:
            self.assertGreaterEqual(report["overall"]["class_counts"][kind], 1, kind)
        self.assertGreater(report["overall"]["duplicates_removed"], 0)
        self.assertTrue(any(group["copies"] > 2 for group in report["dedupe"]))
        self.assertTrue(any(group["sources"] == ["independent_verdict", "user_correction"]
                            for group in report["dedupe"]))

    def test_stream_has_fixed_seed_and_no_wall_clock(self):
        s = synthetic.generate(1)
        self.assertEqual(s["schema"], "ver01.stream/v1")
        self.assertEqual(s["seed"], 1)
        self.assertEqual(s["versions"], ["rules-v1", "rules-v2", "rules-v3"])
        for row in s["feedbacks"]:
            self.assertRegex(row["at"], r"^2026-12-20T\d\d:\d\d:\d\dZ$")
        for row in s["verifications"]:
            if row["item_id"] != "item-017":
                self.assertIsInstance(row["cost"]["tokens"], int)
                self.assertNotIn("at", row)

    def test_stream_generator_has_no_random_module_or_clock_import(self):
        source = (ROOT / "stream.py").read_text(encoding="utf-8")
        for banned in ("import random", "from random", "date.today", "now()", "time.time", "urllib", "socket"):
            self.assertNotIn(banned, source, "stream.py must stay deterministic and offline: %s" % banned)

    def test_protocol_lists_all_classes_and_acceptance(self):
        protocol = read_json(ROOT / "protocol.json")
        self.assertEqual(set(protocol["classes"]), set(CLASSES))
        self.assertEqual(protocol["verifier_error_classes"], ["false_accept", "false_reject"])
        self.assertEqual(protocol["non_error_classes"], ["missing_evidence", "requirement_change"])
        self.assertEqual(protocol["acceptance"]["reproduction_kinds"], list(REQUIRED_KINDS))
        self.assertEqual(protocol["default_seed"], 1)
        self.assertEqual(len(protocol["seeds"]), 20)

    def test_rules_file_covers_every_rule_used_by_decisions(self):
        rules = read_json(ROOT / "rules.json")
        ids = {rule["id"] for rule in rules["rules"]}
        for rule in rules["rules"]:
            self.assertIn(rule["class"], CLASSES)
        report = attribute(synthetic.generate(1))
        for decision in report["decisions"]:
            self.assertIn(decision["basis"]["rule"], ids)
        # Every non-error rule is marked verifier_error false; errors true.
        by_id = {rule["id"]: rule for rule in rules["rules"]}
        for rule_id in ATTRIBUTED_RULES:
            self.assertIn(rule_id, by_id)
        self.assertEqual(by_id["R-FALSE-ACCEPT"]["class"], "false_accept")
        self.assertEqual(by_id["R-FALSE-REJECT"]["class"], "false_reject")
        self.assertEqual(by_id["R-REQ-CHANGE"]["class"], "requirement_change")
        self.assertEqual(by_id["R-MISSING-EVIDENCE-NO-EVIDENCE"]["class"], "missing_evidence")


class CommittedResultsTest(unittest.TestCase):
    def test_committed_report_matches_recomputation(self):
        committed = read_json(ROOT / "results" / "report.json")
        recomputed = attribute(synthetic.generate(1))
        self.assertEqual(committed["overall"], recomputed["overall"])
        self.assertEqual(committed["versions"], recomputed["versions"])
        self.assertEqual(committed["decisions"], recomputed["decisions"])
        self.assertEqual(committed["dedupe"], recomputed["dedupe"])
        self.assertEqual(committed["unattributed"], recomputed["unattributed"])
        self.assertEqual(committed["checks"]["report_problems"], [])

    def test_committed_repro_matches_recomputation(self):
        committed = read_json(ROOT / "results" / "repro.json")
        report = attribute(synthetic.generate(1))
        cases = reproduce(synthetic.generate(1), report)
        self.assertEqual(committed["cases"], cases)
        self.assertEqual(committed["checks"]["repro_problems"], [])
        self.assertEqual(repro_problems(committed["cases"]), [])

    def test_committed_idv_report_matches_recomputation(self):
        committed = read_json(ROOT / "results" / "idv-report.json")
        stream, provenance = idv_adapter.build()
        recomputed = attribute(stream)
        self.assertEqual(committed["overall"], recomputed["overall"])
        self.assertEqual(committed["versions"], recomputed["versions"])
        self.assertEqual(committed["decisions"], recomputed["decisions"])
        self.assertEqual(committed["provenance"], dict(provenance, kind="idv-committed-records"))
        self.assertEqual(committed["checks"]["report_problems"], [])

    def test_committed_report_pins_rules_and_provenance(self):
        committed = read_json(ROOT / "results" / "report.json")
        self.assertEqual(committed["schema"], "ver01.report/v1")
        self.assertEqual(committed["provenance"]["kind"], "synthetic-fixed-seed")
        self.assertEqual(committed["provenance"]["seed"], 1)
        self.assertEqual(committed["rules"]["sha256"], hashlib.sha256((ROOT / "rules.json").read_bytes()).hexdigest())
        self.assertEqual(committed["basis"]["rules_version"], "ver01-attribution-v1")
        self.assertIn("rule", committed["basis"]["decision_basis_fields"])


class IdvAdapterTest(unittest.TestCase):
    def setUp(self):
        self.stream, self.provenance = idv_adapter.build()
        self.report = attribute(self.stream)
        self.version = self.report["versions"]["idv-blind-v1"]

    def test_idv_adapter_reads_twelve_items_and_24_of_24_hits(self):
        self.assertEqual(len(self.stream["items"]), 12)
        self.assertEqual(len(self.stream["verifications"]), 12)
        self.assertEqual(self.provenance["round_hits"], {"round1": 12, "round2": 12, "total": 24})
        self.assertEqual(self.provenance["source"].split(" ")[0], "experiments/idv/verifier")
        self.assertEqual(self.version["verifications"], 12)

    def test_idv_zero_feedback_gives_null_error_rate_not_zero(self):
        self.assertEqual(self.report["overall"]["feedback_raw"], 0)
        self.assertEqual(self.report["overall"]["feedback_deduped"], 0)
        rate = self.version["error_rate"]
        self.assertEqual((rate["numerator"], rate["denominator"]), (0, 0))
        self.assertIsNone(rate["value"])
        self.assertIsNone(self.version["false_accept_rate"]["value"])
        self.assertIsNone(self.version["false_reject_rate"]["value"])

    def test_idv_agreement_is_twelve_of_twelve(self):
        agreement = self.version["reverification_agreement"]
        self.assertEqual((agreement["agreed"], agreement["compared"]), (12, 12))
        self.assertEqual(agreement["value"], 1.0)
        self.assertEqual(agreement["disagreements"], [])
        self.assertEqual(agreement["unknown_rechecks"], [])

    def test_idv_cost_and_escalation_stay_unknown(self):
        cost = self.version["cost"]
        for field in ("tokens", "usd", "human_minutes"):
            self.assertIsNone(cost[field]["sum"])
            self.assertIsNone(cost[field]["mean"])
            self.assertEqual(cost[field]["n_known"], 0)
            self.assertEqual(cost[field]["n_unknown"], 12)
        esc = self.version["human_escalation_rate"]
        self.assertEqual((esc["escalated"], esc["answered"]), (0, 0))
        self.assertIsNone(esc["value"])
        self.assertEqual(esc["unknown_escalation_count"], 12)

    def test_idv_binding_refusal_is_not_a_false_accept(self):
        refusal = self.provenance["binding_refusals"]
        self.assertEqual(len(refusal), 1)
        self.assertEqual(refusal[0]["item_id"], "h12-replaced-contract")
        self.assertEqual(refusal[0]["reason"], "binding")
        self.assertEqual(refusal[0]["verdict"], "insufficient")
        verification = next(v for v in self.stream["verifications"] if v["item_id"] == "h12-replaced-contract")
        self.assertEqual(verification["verdict"], "insufficient")

    def test_idv_repair_is_not_counted_as_reverification_or_error(self):
        repair = self.provenance["repair"]
        self.assertEqual(repair["case"], "H04-wrong-api-revision")
        self.assertEqual((repair["first_failure"], repair["final"], repair["ok"]), ("fail", "pass", True))
        self.assertFalse(repair["counts_as_reverification"])
        self.assertNotIn("repair", self.stream["versions"])

    def test_idv_verdicts_match_answer_key(self):
        key = {row["id"]: row for row in read_json(idv_adapter.IDV_DIR / idv_adapter.ANSWER_KEY)["cases"]}
        truth = self.provenance["truth_by_item"]
        for verification in self.stream["verifications"]:
            row = truth[verification["item_id"]]
            self.assertEqual(verification["verdict"], key[row["case_id"]]["expected"]["result"])
            self.assertEqual(key[row["case_id"]]["kind"] in ("valid", "error", "insufficient"), True)

    def test_idv_adapter_reads_committed_records_read_only(self):
        files = sorted(p for p in idv_adapter.IDV_DIR.rglob("*") if p.is_file())
        before = {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
        with tempfile.TemporaryDirectory(prefix="ver01-idv-") as tmp:
            probe = Path(tmp) / "idv-report.json"
            subprocess.run([sys.executable, "-B", str(ROOT / "run.py"), "--idv", "--out", str(probe)],
                           check=True, capture_output=True)
            self.assertEqual(read_json(probe)["versions"], self.report["versions"])
        after = {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
        self.assertEqual(before, after)
        self.assertEqual(self.provenance["files"][idv_adapter.ANSWER_KEY],
                         hashlib.sha256((idv_adapter.IDV_DIR / idv_adapter.ANSWER_KEY).read_bytes()).hexdigest())


class CliTest(unittest.TestCase):
    def test_cli_run_prints_summary_and_exits_zero(self):
        with tempfile.TemporaryDirectory(prefix="ver01-cli-") as tmp:
            out = subprocess.run(
                [sys.executable, "-B", str(ROOT / "run.py"), "--seed", "1",
                 "--out", str(Path(tmp) / "report.json"), "--repro-out", str(Path(tmp) / "repro.json")],
                capture_output=True, text=True, check=True,
            )
            self.assertEqual(read_json(Path(tmp) / "report.json"), read_json(ROOT / "results" / "report.json"))
        line = out.stdout.strip().splitlines()[-1]
        self.assertTrue(line.startswith("ver01 synthetic seed=1 "), line)
        self.assertIn("feedback=25 deduped=17 errors=6", line)
        self.assertIn("false_accept=4 false_reject=2 missing_evidence=5 requirement_change=3", line)

    def test_cli_idv_mode_prints_idv_summary(self):
        with tempfile.TemporaryDirectory(prefix="ver01-cli-idv-") as tmp:
            out = subprocess.run(
                [sys.executable, "-B", str(ROOT / "run.py"), "--idv", "--out", str(Path(tmp) / "idv.json")],
                capture_output=True, text=True, check=True,
            )
            self.assertEqual(read_json(Path(tmp) / "idv.json"), read_json(ROOT / "results" / "idv-report.json"))
        line = out.stdout.strip().splitlines()[-1]
        self.assertTrue(line.startswith("ver01 idv seed=None "), line)
        self.assertIn("feedback=0 deduped=0 errors=0", line)


class Lines(unittest.TextTestResult):
    def addSuccess(self, test):
        super().addSuccess(test)
        print("ok - %s" % test.id().split(".")[-1])

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        print("skip - %s: %s" % (test.id().split(".")[-1], reason))


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(resultclass=Lines, verbosity=0).run(suite)
    bad = len({test.id().split(" ")[0] for test, _ in result.failures + result.errors})
    ran = result.testsRun - len(result.skipped)
    print("ver01 tests: %d/%d passed%s" % (
        ran - bad, ran, " (%d skipped)" % len(result.skipped) if result.skipped else ""))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
