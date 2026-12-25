#!/usr/bin/env python3
"""Tests for VER-02 (#158): frozen protocol and budget, derivation from attributed errors,
candidate-side and verifier-side disjointness, blind evaluation, holdout rejection of hardcoded
and constant-reject candidates, severe missed-verification / insufficient-evidence cannot
promote, auto_adopt refused, human decision required, and the rollback drill restoring the old
digest.

Run: python3 experiments/ver-02/tests/test_ver02.py
Prints `ok - <name>` lines and a final `ver02 tests: N/N passed` summary.
Standard library only; no wall clock, no network, no model calls, never the real home.
"""
from __future__ import annotations

import copy
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT))

import blind  # noqa: E402
import decision  # noqa: E402
import derive  # noqa: E402
import lifecycle  # noqa: E402
import run  # noqa: E402
import verifier  # noqa: E402

PROTOCOL = verifier.load_protocol()
OLD = verifier.load_json(ROOT / "versions" / "old-v1.json")
TRAINING_CASES = verifier.load_json(ROOT / "samples/training/cases.json")
TRAINING_ANSWERS = verifier.load_json(ROOT / "samples/training/answers.json")
ATTRIBUTION = verifier.load_json(ROOT / "samples/training/attribution.json")
HOLDOUT_CASES = verifier.load_json(ROOT / "samples/holdout/cases.json")
ANSWER_KEY = verifier.load_json(ROOT / "samples/holdout/answer_key.json")
HUMAN_RATE = PROTOCOL["budget"]["human_minutes_per_escalation"]


def committed(name):
    return verifier.load_json(ROOT / "results" / name)


def derive_all():
    return derive.derive_candidates(ROOT, PROTOCOL, base=OLD,
                                    training=(TRAINING_CASES, TRAINING_ANSWERS, ATTRIBUTION))


def evaluate_candidate(version, cases=None, answers=None, old=None):
    cases = HOLDOUT_CASES["cases"] if cases is None else cases
    answers = ANSWER_KEY["answers"] if answers is None else answers
    evaluation = blind.run_candidate(PROTOCOL, old or OLD, version, cases, answers, HUMAN_RATE)
    evaluation["disjoint"] = verifier.disjointness(TRAINING_CASES["cases"], cases)["disjoint"]
    evaluation["sealed_before_unblinding"] = True
    evaluation["expected_old_version_id"] = (old or OLD)["id"]
    return evaluation


class ProtocolTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        digest = verifier.protocol_sha256()
        self.assertEqual(len(digest), 64)
        for name in ("summary.json", "derivation.json", "auto-adopt.json", "rollback-drill.json"):
            self.assertEqual(committed(name)["protocol_sha256"], digest, name)
        summary = committed("summary.json")
        self.assertEqual(summary["old_version"]["digest"], verifier.version_digest(OLD))
        for cid in summary["accepted"] + summary["rejected"] + summary["cannot_promote"]:
            self.assertEqual(committed("decisions/%s.json" % cid)["thresholds_used"], PROTOCOL["thresholds"])
            self.assertEqual(committed("evaluations/%s.json" % cid)["protocol_sha256"], digest)

    def test_frozen_inputs_match_their_recorded_sha256(self):
        self.assertEqual(verifier.verify_frozen_inputs(PROTOCOL, ROOT), [])
        self.assertEqual(set(PROTOCOL["inputs"]), {
            "training_cases", "training_answers", "attribution",
            "holdout_cases", "holdout_answer_key", "old_version",
        })

    def test_tampered_frozen_input_is_reported(self):
        with tempfile.TemporaryDirectory() as scratch:
            copy_root = Path(scratch) / "ver-02"
            shutil.copytree(ROOT, copy_root, ignore=shutil.ignore_patterns("results", "__pycache__"))
            target = copy_root / "samples/holdout/cases.json"
            target.write_text(target.read_text(encoding="utf-8") + " ", encoding="utf-8")
            problems = verifier.verify_frozen_inputs(PROTOCOL, copy_root)
            self.assertEqual(len(problems), 1)
            self.assertIn("holdout_cases", problems[0])

    def test_protocol_freezes_budget_and_thresholds_before_running(self):
        protocol = PROTOCOL
        self.assertEqual(protocol["frozen_at"], "2026-12-25T12:00:00Z")
        for key in ("budget", "thresholds", "decision_rule", "rollback", "required_checks",
                    "disjointness", "blind", "inputs", "decisions"):
            self.assertIn(key, protocol)
        budget = protocol["budget"]
        for key in ("max_candidates", "max_holdout_cases_per_candidate", "max_pairs_total",
                    "max_verifier_invocations", "human_minutes_per_escalation",
                    "max_human_minutes_per_candidate"):
            self.assertIn(key, budget)
        thresholds = protocol["thresholds"]
        self.assertEqual(thresholds["min_holdout_cases"], 16)
        self.assertEqual(thresholds["max_missed_verification_rate"], 0.05)
        self.assertEqual(thresholds["max_false_reject_rate"], 0.05)
        self.assertEqual(thresholds["severe_missed_verification_rate_increase"], 0.05)
        self.assertFalse(thresholds["allow_auto_adopt"])
        self.assertTrue(thresholds["production_enablement_requires_human_decision"])
        self.assertIn("human decision", protocol["decisions"]["production_enablement"])
        self.assertIn("auto_adopt", protocol["decisions"]["production_enablement"])

    def test_loss_order_matches_the_evaluator(self):
        self.assertEqual(PROTOCOL["loss_order"], verifier.LOSS_WEIGHTS)
        self.assertGreater(verifier.LOSS_WEIGHTS["missed_verification_critical"],
                           verifier.LOSS_WEIGHTS["missed_verification"])
        self.assertGreater(verifier.LOSS_WEIGHTS["missed_verification"],
                           verifier.LOSS_WEIGHTS["false_reject"])
        self.assertGreater(verifier.LOSS_WEIGHTS["false_reject"],
                           verifier.LOSS_WEIGHTS["unnecessary_escalation"])
        self.assertGreater(verifier.LOSS_WEIGHTS["denied_insufficient_as_fail"], 0)

    def test_budget_refuses_oversized_runs_before_running(self):
        ok = run.check_budget(PROTOCOL, ["c1"], 16)
        self.assertTrue(ok["ok"])
        too_many = run.check_budget(PROTOCOL, ["c%d" % i for i in range(7)], 16)
        self.assertFalse(too_many["ok"])
        self.assertTrue(any("max_candidates" in p for p in too_many["problems"]))
        too_many_cases = run.check_budget(PROTOCOL, ["c1"], 17)
        self.assertFalse(too_many_cases["ok"])
        self.assertTrue(any("max_holdout_cases_per_candidate" in p for p in too_many_cases["problems"]))
        pairs = run.check_budget(PROTOCOL, ["c%d" % i for i in range(6)], 16)
        self.assertEqual(pairs["pairs"], 96)
        self.assertEqual(pairs["verifier_invocations"], 192)
        self.assertTrue(pairs["ok"])

    def test_committed_run_stays_within_budget(self):
        check = committed("summary.json")["budget_check"]
        self.assertTrue(check["ok"])
        self.assertLessEqual(check["pairs"], PROTOCOL["budget"]["max_pairs_total"])
        self.assertLessEqual(check["verifier_invocations"], PROTOCOL["budget"]["max_verifier_invocations"])


class DerivationTest(unittest.TestCase):
    def test_attribution_counts_only_verifier_errors_and_dedupes(self):
        errors, duplicates = derive.dedupe_and_filter(ATTRIBUTION)
        counted = [e["error_id"] for e in errors]
        self.assertEqual(counted, ["A-01", "A-02", "A-03"])
        self.assertEqual(duplicates, ["A-06"])
        classes = {e["class"] for e in errors}
        self.assertEqual(classes, {"false_accept", "false_reject"})
        for entry in ATTRIBUTION["entries"]:
            if entry["class"] in ("missing_evidence", "requirement_change"):
                self.assertNotIn(entry["error_id"], counted)

    def test_candidate_rules_come_from_the_attributed_fixes(self):
        versions, report = derive_all()
        fix = versions["cand-fix"]
        ids = [rule["id"] for rule in fix["rules"]]
        for rid in ("missing-verification", "claim-mismatch", "authorized-override-allowed"):
            self.assertIn(rid, ids)
        self.assertNotIn("authorized-override-rejected", ids)
        self.assertEqual(report["attributed_errors_counted"], ["A-01", "A-02", "A-03"])
        self.assertEqual(report["duplicates_ignored"], ["A-06"])
        self.assertIn("A-04", report["not_counted"])
        self.assertIn("A-05", report["not_counted"])
        self.assertEqual(report["training_cases_read"],
                         [c["case_id"] for c in TRAINING_CASES["cases"]])
        self.assertEqual(fix["derived_from"]["attributed_errors"], ["A-01", "A-02", "A-03"])

    def test_derive_never_reads_the_holdout(self):
        with tempfile.TemporaryDirectory() as scratch:
            copy_root = Path(scratch) / "ver-02"
            shutil.copytree(ROOT, copy_root, ignore=shutil.ignore_patterns("results", "__pycache__"))
            shutil.rmtree(copy_root / "samples" / "holdout")
            versions, report = derive.derive_candidates(copy_root, PROTOCOL, base=OLD)
            baseline, baseline_report = derive_all()
            self.assertEqual(sorted(versions), sorted(baseline))
            for cid in versions:
                self.assertEqual(verifier.version_digest(versions[cid]),
                                 verifier.version_digest(baseline[cid]), cid)
            self.assertEqual(report, baseline_report)

    def test_derive_report_names_no_holdout_case(self):
        _, report = derive_all()
        text = json.dumps(report)
        for case in HOLDOUT_CASES["cases"]:
            self.assertNotIn(case["case_id"], text)
            self.assertNotIn(case["fingerprint"], text)

    def test_hardcoded_and_constant_reject_candidates_are_present(self):
        versions, report = derive_all()
        self.assertIn("cand-memorize-old", versions)
        self.assertIn("cand-constant-reject", versions)
        self.assertIn("cand-escalate-all", versions)
        self.assertEqual(report["candidates"]["cand-memorize-old"]["derived_from"]["kind"],
                         "memorize-old-cases")
        self.assertEqual(report["candidates"]["cand-constant-reject"]["derived_from"]["kind"],
                         "constant-reject")
        self.assertEqual(versions["cand-constant-reject"]["rules"][0]["verdict"], "fail")
        self.assertEqual(versions["cand-escalate-all"]["rules"][0]["verdict"], "insufficient")

    def test_candidate_rule_documents_are_valid(self):
        versions, _ = derive_all()
        for cid, version in versions.items():
            self.assertEqual(verifier.check_rule_version(version), [], cid)
            self.assertEqual(version["id"], cid)
            self.assertNotEqual(verifier.version_digest(version), verifier.version_digest(OLD), cid)

    def test_rule_version_validator_catches_malformed_versions(self):
        bad = copy.deepcopy(OLD)
        bad["rules"].append({"id": "verify-failed", "priority": 1, "when": {}, "verdict": "fail"})
        self.assertTrue(any("duplicate id" in p for p in verifier.check_rule_version(bad)))
        bad = copy.deepcopy(OLD)
        bad["rules"][0]["verdict"] = "maybe"
        self.assertTrue(any("bad verdict" in p for p in verifier.check_rule_version(bad)))
        bad = copy.deepcopy(OLD)
        bad["rules"][0]["priority"] = "first"
        self.assertTrue(any("priority" in p for p in verifier.check_rule_version(bad)))
        bad = copy.deepcopy(OLD)
        bad["default_verdict"] = "unknown"
        self.assertTrue(any("default_verdict" in p for p in verifier.check_rule_version(bad)))


class DisjointnessTest(unittest.TestCase):
    def test_holdout_is_disjoint_from_training_by_id_and_fingerprint(self):
        result = verifier.disjointness(TRAINING_CASES["cases"], HOLDOUT_CASES["cases"])
        self.assertTrue(result["disjoint"])
        self.assertEqual(result["id_overlap"], [])
        self.assertEqual(result["fingerprint_overlap"], [])
        self.assertEqual(result["training_cases"], 12)
        self.assertEqual(result["holdout_cases"], 16)
        self.assertTrue(committed("summary.json")["disjointness"]["disjoint"])

    def test_overlap_is_detected(self):
        leaked = copy.deepcopy(HOLDOUT_CASES["cases"])
        leaked[0]["case_id"] = TRAINING_CASES["cases"][0]["case_id"]
        result = verifier.disjointness(TRAINING_CASES["cases"], leaked)
        self.assertFalse(result["disjoint"])
        self.assertEqual(result["id_overlap"], [TRAINING_CASES["cases"][0]["case_id"]])
        same_fp = copy.deepcopy(HOLDOUT_CASES["cases"])
        same_fp[0]["fingerprint"] = TRAINING_CASES["cases"][0]["fingerprint"]
        result = verifier.disjointness(TRAINING_CASES["cases"], same_fp)
        self.assertFalse(result["disjoint"])
        self.assertTrue(result["fingerprint_overlap"])

    def test_holdout_cases_file_carries_no_expected_verdict(self):
        for case in HOLDOUT_CASES["cases"]:
            self.assertNotIn("expected", case)
            self.assertNotIn("critical", case)
        for case in TRAINING_CASES["cases"]:
            self.assertNotIn("expected", case)

    def test_overlapping_holdout_is_not_promoted(self):
        versions, _ = derive_all()
        leaked = copy.deepcopy(HOLDOUT_CASES["cases"])
        leaked[0]["case_id"] = TRAINING_CASES["cases"][0]["case_id"]
        answers = copy.deepcopy(ANSWER_KEY["answers"])
        answers[leaked[0]["case_id"]] = answers["H-01"]
        evaluation = evaluate_candidate(versions["cand-fix"], cases=leaked, answers=answers)
        evaluation["disjoint"] = False
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "cannot_promote")
        self.assertFalse(outcome["checks"]["integrity"]["ok"])
        self.assertTrue(any("disjoint" in r for r in outcome["reasons"]))


class BlindTest(unittest.TestCase):
    def test_arm_order_is_deterministic_and_balanced(self):
        sha = verifier.protocol_sha256()
        first = [blind.arm_labels(sha, case["case_id"]) for case in HOLDOUT_CASES["cases"]]
        second = [blind.arm_labels(sha, case["case_id"]) for case in HOLDOUT_CASES["cases"]]
        self.assertEqual(first, second)
        self.assertEqual(first.count(("A", "B")), 7)
        self.assertEqual(first.count(("B", "A")), 9)
        self.assertTrue(all(order in (("A", "B"), ("B", "A")) for order in first))

    def test_judge_only_sees_expected_and_unlabeled_verdicts(self):
        judgement = blind.judge({"case_id": "X-1"}, "fail", True, "pass", "fail")
        self.assertEqual(judgement["winner"], "B")
        self.assertEqual(judgement["a"]["loss"], "missed_verification_critical")
        self.assertEqual(judgement["b"]["loss"], "correct")
        self.assertEqual(set(judgement), {"case_id", "winner", "a", "b"})
        self.assertNotIn("old", json.dumps(judgement))
        self.assertNotIn("candidate", json.dumps(judgement))

    def test_tie_has_no_winner(self):
        judgement = blind.judge({"case_id": "X-2"}, "pass", False, "pass", "pass")
        self.assertEqual(judgement["winner"], "tie")

    def test_sealed_judgements_are_blind_and_unblind_back(self):
        row = {"case_id": "H-01", "expected": "pass", "critical": False,
               "order": ("B", "A"), "old": "pass", "candidate": "fail"}
        sealed, unblinding = blind.seal_judgements([row])
        self.assertNotIn("old", json.dumps(sealed))
        self.assertNotIn("candidate", json.dumps(sealed))
        self.assertEqual(unblinding["H-01"], {"A": "candidate", "B": "old"})
        old_rows, new_rows = blind.unblind(sealed, unblinding)
        self.assertEqual([r["verdict"] for r in old_rows], ["pass"])
        self.assertEqual([r["verdict"] for r in new_rows], ["fail"])

    def test_blind_order_does_not_change_the_result(self):
        versions, _ = derive_all()
        evaluation = evaluate_candidate(versions["cand-fix"])
        flipped = copy.deepcopy(evaluation["labelled"])
        original_sha = verifier.protocol_sha256
        try:
            verifier.protocol_sha256 = lambda path=None: "f" * 64
            # Re-run the same case rows under a different blind order by re-sealing.
            relabel = []
            for row in evaluation["labelled"]:
                other = blind.arm_labels("f" * 64, row["case_id"])
                relabel.append({**row, "order": other, "old": row["candidate"], "candidate": row["old"]})
            sealed, unblinding = blind.seal_judgements(relabel)
            old_rows, new_rows = blind.unblind(sealed, unblinding)
        finally:
            verifier.protocol_sha256 = original_sha
        # The unblinded verdict multisets reflect the swapped labels; per-case accuracy by label
        # is symmetric, so the counts must match the evaluation's swapped side exactly.
        self.assertEqual(len(old_rows), len(evaluation["rows"]["old"]))
        self.assertEqual(sorted((r["case_id"], r["verdict"]) for r in new_rows),
                         sorted((r["case_id"], r["verdict"]) for r in evaluation["rows"]["old"]))

    def test_judgements_are_sealed_before_unblinding(self):
        evaluation = committed("evaluations/cand-fix.json")
        self.assertEqual(len(evaluation["sealed_judgements"]), len(HOLDOUT_CASES["cases"]))
        for judgement in evaluation["sealed_judgements"]:
            self.assertNotIn("candidate", judgement["a"]["loss"])
            self.assertEqual(set(judgement["a"]), {"verdict", "loss", "weight"})
        self.assertEqual(len(evaluation["unblinding"]), len(HOLDOUT_CASES["cases"]))
        self.assertTrue(evaluation["sealed_before_unblinding"])


class HoldoutMetricsTest(unittest.TestCase):
    def test_old_version_misses_and_false_rejects_on_holdout(self):
        rows = []
        for case in HOLDOUT_CASES["cases"]:
            answer = ANSWER_KEY["answers"][case["case_id"]]
            result = verifier.evaluate(OLD, case)
            outcome = verifier.classify(answer["expected"], answer["critical"], result["verdict"])
            rows.append({**outcome, "case_id": case["case_id"]})
        summary = verifier.summarize(rows, HUMAN_RATE)
        self.assertEqual(summary["counts"]["missed_verification"], 2)
        self.assertEqual(summary["counts"]["missed_critical"], 2)
        self.assertEqual(summary["counts"]["false_reject"], 2)
        self.assertEqual(summary["counts"]["errors"], 4)
        self.assertEqual(summary["rates"]["missed_verification"], 0.125)
        self.assertAlmostEqual(summary["human_minutes"], 3 * HUMAN_RATE)

    def test_hardcoded_candidate_memorizes_training_but_fails_holdout(self):
        versions, _ = derive_all()
        memorize = versions["cand-memorize-old"]
        # Perfect on the training cases it memorized...
        training_errors = 0
        for case in TRAINING_CASES["cases"]:
            expected = TRAINING_ANSWERS["answers"][case["case_id"]]["expected"]
            if verifier.evaluate(memorize, case)["verdict"] != expected:
                training_errors += 1
        self.assertEqual(training_errors, 0)
        # ...but no better than the old version on the unseen holdout.
        evaluation = evaluate_candidate(memorize)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertFalse(outcome["promote_eligible"])
        self.assertEqual(evaluation["new_summary"]["counts"]["errors"],
                         evaluation["old_summary"]["counts"]["errors"])
        self.assertTrue(any("missed-verification rate" in r for r in outcome["reasons"]))
        self.assertTrue(any("not strictly fewer" in r for r in outcome["reasons"]))
        self.assertEqual(committed("decisions/cand-memorize-old.json")["outcome"], "rejected")

    def test_constant_reject_candidate_is_caught_by_holdout_metrics(self):
        versions, _ = derive_all()
        evaluation = evaluate_candidate(versions["cand-constant-reject"])
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertFalse(outcome["checks"]["thresholds"]["ok"])
        self.assertTrue(any("false-reject rate" in r for r in outcome["reasons"]))
        self.assertTrue(any("denied-insufficient-as-fail" in r for r in outcome["reasons"]))
        self.assertEqual(evaluation["new_summary"]["counts"]["missed_verification"], 0)
        self.assertGreater(evaluation["new_summary"]["counts"]["false_reject"], 0)
        self.assertEqual(committed("decisions/cand-constant-reject.json")["outcome"], "rejected")

    def test_escalate_everything_candidate_is_caught_by_human_escalation(self):
        versions, _ = derive_all()
        evaluation = evaluate_candidate(versions["cand-escalate-all"])
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertTrue(any("human escalation rate increased" in r for r in outcome["reasons"]))
        self.assertEqual(evaluation["new_summary"]["counts"]["missed_verification"], 0)
        self.assertEqual(evaluation["new_summary"]["counts"]["escalated"], 16)
        self.assertEqual(evaluation["delta"]["human_minutes"], 13 * HUMAN_RATE)

    def test_overreach_candidate_is_rejected_by_the_denied_insufficient_threshold(self):
        versions, _ = derive_all()
        evaluation = evaluate_candidate(versions["cand-fix-plus-overreach"])
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertTrue(any("denied-insufficient-as-fail" in r for r in outcome["reasons"]))
        self.assertEqual(evaluation["new_summary"]["counts"]["denied_insufficient_as_fail"], 1)

    def test_honest_fix_is_promote_eligible_with_reported_deltas(self):
        versions, _ = derive_all()
        evaluation = evaluate_candidate(versions["cand-fix"])
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "promote_eligible")
        self.assertTrue(outcome["promote_eligible"])
        self.assertFalse(outcome["production_enabled"])
        self.assertTrue(outcome["human_decision_required"])
        old, new, delta = evaluation["old_summary"], evaluation["new_summary"], evaluation["delta"]
        self.assertEqual(new["counts"]["errors"], 0)
        self.assertEqual(delta["missed_verification_count"], -2)
        self.assertEqual(delta["missed_critical_count"], -2)
        self.assertEqual(delta["false_reject_count"], -2)
        self.assertEqual(delta["human_escalation_count"], 0)
        self.assertEqual(delta["human_escalation_rate"], 0.0)
        self.assertEqual(delta["human_minutes"], 0.0)
        self.assertEqual(old["human_minutes"], new["human_minutes"])
        self.assertEqual(new["counts"]["escalated"], 3)

    def test_committed_summary_matches_driver_outcomes(self):
        summary = committed("summary.json")
        self.assertEqual(summary["candidates_total"], 5)
        self.assertEqual(summary["accepted"], ["cand-fix"])
        self.assertEqual(summary["rejected"], ["cand-constant-reject", "cand-escalate-all",
                                               "cand-fix-plus-overreach", "cand-memorize-old"])
        self.assertEqual(summary["cannot_promote"], [])
        self.assertTrue(summary["rollback_ok"])
        for cid, row in summary["candidates"].items():
            self.assertEqual(committed("decisions/%s.json" % cid)["outcome"], row["outcome"])
            self.assertEqual(committed("evaluations/%s.json" % cid)["delta"], row["delta"])


class DecisionRuleTest(unittest.TestCase):
    def setUp(self):
        versions, _ = derive_all()
        self.fix = versions["cand-fix"]
        self.base = evaluate_candidate(self.fix)

    def test_severe_missed_verification_increase_is_rejected(self):
        evaluation = copy.deepcopy(self.base)
        # Make the candidate miss 3 more failing cases it used to catch: 2 critical and 1 normal.
        flipped = 0
        for row in evaluation["rows"]["candidate"]:
            if flipped < 3 and row["expected"] == "fail" and row["verdict"] == "fail":
                flipped += 1
                row.update({"verdict": "pass", "missed_verification": True,
                            "missed_critical": row["critical"],
                            "error": True,
                            "loss": "missed_verification_critical" if row["critical"] else "missed_verification",
                            "weight": verifier.LOSS_WEIGHTS[
                                "missed_verification_critical" if row["critical"] else "missed_verification"]})
        evaluation["new_summary"] = verifier.summarize(evaluation["rows"]["candidate"], HUMAN_RATE)
        evaluation["delta"] = verifier.delta_between(
            evaluation["old_summary"], evaluation["new_summary"], HUMAN_RATE)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertFalse(outcome["checks"]["severe_missed_verification"]["ok"])
        self.assertTrue(any("severe missed-verification increase" in r for r in outcome["reasons"]))
        self.assertGreaterEqual(evaluation["delta"]["missed_verification_rate"],
                                PROTOCOL["thresholds"]["severe_missed_verification_rate_increase"])

    def test_single_new_critical_miss_is_severe(self):
        # A holdout where the old version misses no critical case and the candidate misses one.
        rows = []
        for index in range(16):
            expected = "fail" if index < 8 else "pass"
            critical = index < 8
            if index == 0:
                rows.append({"case_id": "S-%02d" % index, "expected": expected, "critical": critical,
                             "verdict": "pass", "loss": "missed_verification_critical",
                             "weight": verifier.LOSS_WEIGHTS["missed_verification_critical"],
                             "missed_verification": True, "missed_critical": True,
                             "false_reject": False, "escalated": False, "error": True,
                             "determinate": True})
            else:
                outcome = verifier.classify(expected, critical, expected)
                rows.append({"case_id": "S-%02d" % index, "expected": expected, "critical": critical,
                             "verdict": expected, **outcome})
        old_rows = []
        for row in rows:
            ok = verifier.classify(row["expected"], row["critical"], row["expected"])
            old_rows.append({**row, "verdict": row["expected"], **ok})
        old_summary = verifier.summarize(old_rows, HUMAN_RATE)
        new_summary = verifier.summarize(rows, HUMAN_RATE)
        evaluation = copy.deepcopy(self.base)
        evaluation["old_summary"], evaluation["new_summary"] = old_summary, new_summary
        evaluation["delta"] = verifier.delta_between(old_summary, new_summary, HUMAN_RATE)
        self.assertEqual(evaluation["delta"]["missed_critical_count"], 1)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertTrue(any("critical missed count" in r for r in outcome["reasons"]))

    def test_insufficient_evidence_small_holdout_cannot_promote(self):
        cases = HOLDOUT_CASES["cases"][:8]
        answers = {k: ANSWER_KEY["answers"][k] for k in [c["case_id"] for c in cases]}
        evaluation = evaluate_candidate(self.fix, cases=cases, answers=answers)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "cannot_promote")
        self.assertFalse(outcome["promote_eligible"])
        self.assertTrue(any("frozen minimum is 16" in r for r in outcome["reasons"]))

    def test_unknown_expected_verdict_makes_evidence_insufficient(self):
        answers = copy.deepcopy(ANSWER_KEY["answers"])
        answers["H-01"] = {"expected": "maybe", "critical": False, "fingerprint": ""}
        evaluation = evaluate_candidate(self.fix, answers=answers)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "cannot_promote")
        self.assertTrue(any("unknown expected verdict" in r for r in outcome["reasons"]))
        self.assertEqual(evaluation["new_summary"]["determinate"], 15)

    def test_unchanged_candidate_cannot_promote(self):
        evaluation = evaluate_candidate(OLD)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "cannot_promote")
        self.assertTrue(any("equals the old digest" in r for r in outcome["reasons"]))

    def test_unsealed_judgements_cannot_promote(self):
        evaluation = copy.deepcopy(self.base)
        evaluation["sealed_before_unblinding"] = False
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "cannot_promote")

    def test_human_minutes_over_budget_is_rejected(self):
        evaluation = copy.deepcopy(self.base)
        rows = []
        for row in evaluation["rows"]["candidate"]:
            row = dict(row)
            row["escalated"] = True
            rows.append(row)
        evaluation["new_summary"] = verifier.summarize(rows, 10.0)
        evaluation["delta"] = verifier.delta_between(
            evaluation["old_summary"], evaluation["new_summary"], 10.0)
        outcome = decision.evaluate_candidate(PROTOCOL, evaluation)
        self.assertEqual(outcome["outcome"], "rejected")
        self.assertTrue(any("human minutes" in r for r in outcome["reasons"]))
        self.assertFalse(outcome["checks"]["budget"]["ok"])

    def test_no_cases_is_unknown_not_zero(self):
        summary = verifier.summarize([], HUMAN_RATE)
        self.assertEqual(summary["rates"], {"unknown": "no cases"})
        self.assertEqual(summary["counts"]["errors"], 0)
        self.assertEqual(summary["human_minutes"], 0.0)
        self.assertIsNone(verifier.metric_from_summary(summary, "missed_verification"))
        delta = verifier.delta_between(summary, summary, HUMAN_RATE)
        self.assertEqual(delta["missed_verification_count"], 0)

    def test_classify_covers_every_case_type(self):
        expected_rows = [
            ("pass", "pass", "correct", False, False),
            ("pass", "fail", "false_reject", False, False),
            ("pass", "insufficient", "unnecessary_escalation", True, False),
            ("fail", "fail", "correct", False, False),
            ("fail", "pass", "missed_verification", False, True),
            ("fail", "insufficient", "escalated_failure", True, False),
            ("insufficient", "insufficient", "correct", True, False),
            ("insufficient", "pass", "missed_verification", False, True),
            ("insufficient", "fail", "denied_insufficient_as_fail", False, False),
        ]
        for expected, actual, loss, escalated, missed in expected_rows:
            outcome = verifier.classify(expected, False, actual)
            self.assertEqual(outcome["loss"], loss, (expected, actual))
            self.assertEqual(outcome["escalated"], escalated, (expected, actual))
            self.assertEqual(outcome["missed_verification"], missed, (expected, actual))
        critical = verifier.classify("fail", True, "pass")
        self.assertEqual(critical["loss"], "missed_verification_critical")
        self.assertTrue(critical["missed_critical"])
        unknown = verifier.classify(None, False, "pass")
        self.assertEqual(unknown["loss"], "unknown_expected")
        self.assertFalse(unknown["determinate"])
        self.assertFalse(unknown["error"])


class HumanDecisionTest(unittest.TestCase):
    def test_auto_adopt_is_always_refused(self):
        record = decision.auto_adopt(PROTOCOL, {"candidate_id": "cand-fix"})
        self.assertTrue(record["refused"])
        self.assertFalse(record["allowed"])
        self.assertFalse(record["production_enabled"])
        self.assertIn("human decision", record["reason"])
        committed_auto = committed("auto-adopt.json")
        self.assertTrue(committed_auto["refused"])
        self.assertEqual(committed_auto["candidate_id"], "cand-fix")

    def test_promote_eligible_never_enables_production(self):
        outcome = decision.evaluate_candidate(PROTOCOL, evaluate_candidate(
            derive_all()[0]["cand-fix"]))
        self.assertTrue(outcome["promote_eligible"])
        self.assertFalse(outcome["production_enabled"])
        self.assertTrue(outcome["human_decision_required"])
        self.assertTrue(outcome["auto_adopt_refused"])
        self.assertFalse(outcome["auto_adopt_allowed"])

    def test_apply_requires_a_recorded_human_decision(self):
        state = lifecycle.initial_state(OLD)
        sha = verifier.protocol_sha256()
        versions, _ = derive_all()
        missing = lifecycle.apply_candidate(state, versions["cand-fix"], None, sha)
        self.assertFalse(missing["applied"])
        self.assertFalse(missing["production_enabled"])
        self.assertTrue(any("human decision is missing" in p for p in missing["problems"]))
        auto = {"kind": "auto_adopt", "decision": "approve", "decided_by": "machine",
                "protocol_sha256": sha}
        refused = lifecycle.apply_candidate(state, versions["cand-fix"], auto, sha)
        self.assertFalse(refused["applied"])
        self.assertTrue(any("auto_adopt is refused" in p for p in refused["problems"]))
        wrong_digest = {"kind": "human_decision", "decision": "approve", "decided_by": "a human",
                        "protocol_sha256": "0" * 64}
        mismatched = lifecycle.apply_candidate(state, versions["cand-fix"], wrong_digest, sha)
        self.assertFalse(mismatched["applied"])
        self.assertTrue(any("protocol sha256" in p for p in mismatched["problems"]))
        no_decider = {"kind": "human_decision", "decision": "approve", "decided_by": " ",
                      "protocol_sha256": sha}
        self.assertFalse(lifecycle.apply_candidate(state, versions["cand-fix"], no_decider, sha)["applied"])
        declined = {"kind": "human_decision", "decision": "decline", "decided_by": "a human",
                    "protocol_sha256": sha}
        self.assertFalse(lifecycle.apply_candidate(state, versions["cand-fix"], declined, sha)["applied"])
        self.assertEqual(state["active"]["digest"], verifier.version_digest(OLD))

    def test_approved_human_decision_applies_in_production(self):
        state = lifecycle.initial_state(OLD)
        sha = verifier.protocol_sha256()
        versions, _ = derive_all()
        approval = {"kind": "human_decision", "decision": "approve", "decided_by": "release owner",
                    "simulated": False, "protocol_sha256": sha}
        applied = lifecycle.apply_candidate(state, versions["cand-fix"], approval, sha, production=True)
        self.assertTrue(applied["applied"])
        self.assertTrue(applied["production_enabled"])
        self.assertEqual(applied["state"]["active"]["id"], "cand-fix")
        self.assertEqual(applied["state"]["previous"]["id"], "ver-v1")
        self.assertEqual(lifecycle.check_state(applied["state"]), [])

    def test_simulated_decision_cannot_enable_production(self):
        state = lifecycle.initial_state(OLD)
        sha = verifier.protocol_sha256()
        versions, _ = derive_all()
        simulated = {"kind": "human_decision", "decision": "approve",
                     "decided_by": "drill human (simulated)", "simulated": True, "protocol_sha256": sha}
        attempt = lifecycle.apply_candidate(state, versions["cand-fix"], simulated, sha, production=True)
        self.assertFalse(attempt["applied"])
        self.assertFalse(attempt["production_enabled"])
        self.assertTrue(any("simulated" in p for p in attempt["problems"]))
        drill_only = lifecycle.apply_candidate(state, versions["cand-fix"], simulated, sha, production=False)
        self.assertTrue(drill_only["applied"])
        self.assertFalse(drill_only["production_enabled"])


class RollbackTest(unittest.TestCase):
    def setUp(self):
        self.state = lifecycle.initial_state(OLD)
        self.sha = verifier.protocol_sha256()
        self.versions, _ = derive_all()
        self.simulated = {"kind": "human_decision", "decision": "approve",
                          "decided_by": "drill human (simulated)", "simulated": True,
                          "protocol_sha256": self.sha}
        self.applied = lifecycle.apply_candidate(
            self.state, self.versions["cand-fix"], self.simulated, self.sha)
        self.mid = self.applied["state"]

    def test_rollback_triggers_fire_on_thresholds(self):
        old_summary = committed("evaluations/cand-fix.json")["old_summary"]
        clean = committed("evaluations/cand-fix.json")["new_summary"]
        clean_delta = verifier.delta_between(old_summary, clean, HUMAN_RATE)
        self.assertEqual(lifecycle.rollback_triggers(PROTOCOL, self.sha, old_summary, clean, clean_delta), [])
        # severe missed-verification increase
        bad_rows = []
        for row in committed("evaluations/cand-fix.json")["rows"]["candidate"]:
            row = dict(row)
            if row["expected"] == "fail" and row["verdict"] == "fail":
                outcome = verifier.classify("fail", row["critical"], "pass")
                row.update({"verdict": "pass", "missed_verification": True,
                            "missed_critical": outcome["missed_critical"], "error": True,
                            "loss": outcome["loss"], "weight": outcome["weight"],
                            "false_reject": outcome["false_reject"], "escalated": outcome["escalated"],
                            "determinate": True})
            bad_rows.append(row)
        bad_summary = verifier.summarize(bad_rows, HUMAN_RATE)
        bad_delta = verifier.delta_between(old_summary, bad_summary, HUMAN_RATE)
        fired = lifecycle.rollback_triggers(PROTOCOL, self.sha, old_summary, bad_summary, bad_delta,
                                            expected_protocol_sha=self.sha)
        self.assertIn("severe_missed_verification_increase", fired)
        self.assertIn("missed_verification_rate_above_max", fired)
        mismatch = lifecycle.rollback_triggers(PROTOCOL, "0" * 64, old_summary, clean, clean_delta,
                                               expected_protocol_sha=self.sha)
        self.assertIn("protocol_sha256_mismatch", mismatch)

    def test_rollback_restores_the_old_id_and_digest(self):
        old_digest = verifier.version_digest(OLD)
        self.assertEqual(self.state["active"]["digest"], old_digest)
        self.assertNotEqual(self.mid["active"]["digest"], old_digest)
        self.assertTrue(self.applied["applied"])
        result = lifecycle.rollback(self.mid, ["severe_missed_verification_increase"], PROTOCOL,
                                    self.sha, self.sha)
        self.assertTrue(result["rolled_back"])
        self.assertEqual(result["restored_id"], OLD["id"])
        self.assertEqual(result["restored_digest"], old_digest)
        self.assertEqual(result["state"]["active"]["id"], OLD["id"])
        self.assertEqual(result["state"]["active"]["digest"], old_digest)
        self.assertEqual(result["state"]["previous"], None)
        self.assertEqual(lifecycle.check_state(result["state"]), [])
        events = [entry["event"] for entry in result["state"]["history"]]
        self.assertEqual(events, ["initial", "apply", "rollback"])

    def test_rollback_refuses_without_trigger_or_previous(self):
        no_trigger = lifecycle.rollback(self.mid, [], PROTOCOL, self.sha, self.sha)
        self.assertFalse(no_trigger["rolled_back"])
        self.assertTrue(any("no rollback trigger" in p for p in no_trigger["problems"]))
        self.assertEqual(no_trigger["state"]["active"]["id"], "cand-fix")
        mismatch = lifecycle.rollback(self.mid, ["severe_missed_verification_increase"],
                                      PROTOCOL, self.sha, "0" * 64)
        self.assertFalse(mismatch["rolled_back"])
        self.assertTrue(any("protocol sha256 mismatch" in p for p in mismatch["problems"]))
        self.assertEqual(mismatch["state"]["active"]["id"], "cand-fix")
        unknown = lifecycle.rollback(self.mid, ["not-a-trigger"], PROTOCOL, self.sha, self.sha)
        self.assertFalse(unknown["rolled_back"])
        fresh = lifecycle.rollback(self.state, ["severe_missed_verification_increase"], PROTOCOL,
                                   self.sha, self.sha)
        self.assertFalse(fresh["rolled_back"])
        self.assertTrue(any("no previous version" in p for p in fresh["problems"]))
        self.assertEqual(fresh["state"]["active"]["id"], OLD["id"])

    def test_tampered_active_state_is_detected(self):
        tampered = copy.deepcopy(self.mid)
        tampered["active"]["digest"] = "0" * 64
        problems = lifecycle.check_state(tampered)
        self.assertTrue(any("does not match" in p for p in problems))
        tampered = copy.deepcopy(self.mid)
        tampered["active"]["version"]["default_verdict"] = "bogus"
        self.assertTrue(lifecycle.check_state(tampered))

    def test_committed_drill_applies_then_rolls_back(self):
        drill = committed("rollback-drill.json")
        self.assertTrue(drill["restores_old_digest"])
        self.assertTrue(drill["apply"]["applied"])
        self.assertFalse(drill["apply"]["production_enabled"])
        self.assertTrue(drill["apply"]["changed_from_old"])
        self.assertEqual(drill["apply"]["active_id"], "cand-fix")
        self.assertTrue(drill["rollback"]["rolled_back"])
        self.assertEqual(drill["rollback"]["restored_id"], "ver-v1")
        self.assertEqual(drill["rollback"]["restored_digest"], drill["old_digest"])
        self.assertEqual(drill["final_state"]["active"]["digest"], drill["old_digest"])
        self.assertEqual(drill["final_state"]["active"]["id"], "ver-v1")
        self.assertEqual(drill["state_checks"], [])
        self.assertIn("severe_missed_verification_increase", drill["observation"]["triggers_fired"])
        self.assertGreater(drill["observation"]["delta"]["missed_verification_count"], 0)
        self.assertGreaterEqual(drill["observation"]["delta"]["missed_verification_rate"],
                                PROTOCOL["thresholds"]["severe_missed_verification_rate_increase"])
        self.assertEqual(len(drill["observation"]["triggers_fired"]), len(set(drill["observation"]["triggers_fired"])))

    def test_drill_refuses_auto_adopt_and_simulated_production_enablement(self):
        drill = committed("rollback-drill.json")
        self.assertTrue(drill["auto_adopt"]["refused"])
        self.assertFalse(drill["auto_adopt"]["allowed"])
        self.assertFalse(drill["auto_adopt"]["production_enabled"])
        attempt = drill["production_attempt_with_simulated_decision"]
        self.assertFalse(attempt["applied"])
        self.assertFalse(attempt["production_enabled"])
        self.assertTrue(attempt["active_unchanged"])
        self.assertTrue(any("simulated" in p for p in attempt["problems"]))
        refused = {row["case"]: row for row in drill["refused"]}
        self.assertFalse(refused["no trigger"]["rolled_back"])
        self.assertTrue(refused["no trigger"]["active_unchanged"])
        self.assertFalse(refused["protocol mismatch"]["rolled_back"])
        self.assertTrue(refused["protocol mismatch"]["active_unchanged"])

    def test_committed_summary_reports_rollback_ok(self):
        summary = committed("summary.json")
        self.assertTrue(summary["rollback_ok"])
        self.assertEqual(summary["rollback"]["old_digest"], verifier.version_digest(OLD))
        self.assertEqual(summary["rollback"]["rollback"]["restored_digest"], summary["rollback"]["old_digest"])
        self.assertNotEqual(summary["rollback"]["candidate_digest"], summary["rollback"]["old_digest"])


class ResultsHygieneTest(unittest.TestCase):
    def test_results_files_are_valid_json_and_carry_no_machine_paths(self):
        files = sorted((ROOT / "results").rglob("*.json"))
        self.assertGreaterEqual(len(files), 18)
        for path in files:
            text = path.read_text(encoding="utf-8")
            json.loads(text)
            self.assertNotIn("/Users/", text, path.name)
            self.assertNotIn("~/.harness", text, path.name)

    def test_summary_rows_report_all_three_required_metrics(self):
        summary = committed("summary.json")
        for cid, row in summary["candidates"].items():
            delta = row["delta"]
            for key in ("missed_verification_count", "missed_verification_rate",
                        "false_reject_count", "false_reject_rate",
                        "human_escalation_count", "human_escalation_rate", "human_minutes"):
                self.assertIn(key, delta, (cid, key))
            for side in ("old_summary", "new_summary"):
                summary_side = row[side]
                self.assertIn("missed_verification", summary_side["rates"])
                self.assertIn("false_reject", summary_side["rates"])
                self.assertIn("human_escalation", summary_side["rates"])
                self.assertIn("human_minutes", summary_side)


def main() -> int:
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        if result.wasSuccessful():
            print("ok - %s" % case.id().split(".")[-1])
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (case.id().split(".")[-1], trace))
    print("ver02 tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
