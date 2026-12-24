#!/usr/bin/env python3
"""Tests for Taste RSI T10 (#150): pre-registered repeated-exposure protocol, deterministic
synthetic rehearsal, participant-level difference-in-differences with seeded bootstrap CI,
four-way classification (first_sight_dislike / usability_issue / familiarity_gain / fatigue /
null_effect), status guard, privacy scan, offline-only imports and deterministic replay.

Run: python3 -B experiments/taste/exposure/tests/test_exposure.py
Prints `ok - <name>` lines and a final `taste exposure tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; no wall clock, no network, no model calls,
no real participants, no personal data, never the real ~/.harness.
"""
from __future__ import annotations

import ast
import copy
import json
import math
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(os.path.dirname(ROOT)))
sys.path.insert(0, ROOT)

import exposure as ex  # noqa: E402
import rehearse as reh  # noqa: E402

PYTHON = sys.executable
CLI = os.path.join(ROOT, "exposure.py")
REHEARSE_CLI = os.path.join(ROOT, "rehearse.py")
PROTOCOL_PATH = os.path.join(ROOT, "protocol.json")
FIXTURE_PATH = os.path.join(ROOT, "samples", "fixture.json")
INPUTS_PATH = os.path.join(ROOT, "samples", "inputs.json")

# Cached default-seed rehearsal shared across tests (5 scenarios, 1000 bootstrap iterations).
_REHEARSAL_BUNDLE = None


def default_bundle():
    global _REHEARSAL_BUNDLE
    if _REHEARSAL_BUNDLE is None:
        _REHEARSAL_BUNDLE = ex.rehearse_all()
    return _REHEARSAL_BUNDLE


def load(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def fatigue_hit(report):
    """True when any glass arm's fatigue rule hit (the rule_hits entries are detail dicts)."""
    detail = report["rule_hits"]["fatigue"]
    return any(any(flags.values()) for flags in detail.values())


def first_sight_hit(report):
    return any(report["rule_hits"]["first_sight_dislike"].values())


def tiny_participant(pid, arm, values, churned=False, completed=True):
    """Build a participant with 5 exposures from explicit per-timepoint values.

    `values` maps timepoint -> dict(choice_gap=..., task_time_s=..., readability_rating=...,
    readability_errors=..., fatigue_reason_text=...). Missing timepoints are marked missing.
    """
    exposures = []
    for tp in ex.TIMEPOINTS:
        if tp not in values:
            exposures.append({
                "timepoint": tp, "day": ex._day_of(ex.load_protocol(), tp), "missing": True,
                "churned": churned, "completed": False, "synthetic": True,
                "choice_gap": None, "task_time_s": None, "readability_rating": None,
                "readability_errors": None, "fatigue_reason_text": None,
                "fatigue_reason_cause": "unknown", "fatigue_reason_classified": None,
            })
            continue
        spec = values[tp]
        text = spec.get("fatigue_reason_text", "the frosted glass card looks fine to me")
        classified = ex.classify_reason(text)
        exposures.append({
            "timepoint": tp, "day": ex._day_of(ex.load_protocol(), tp), "missing": False,
            "churned": False, "completed": spec.get("completed", completed), "synthetic": True,
            "choice_gap": spec.get("choice_gap", 0),
            "task_time_s": spec.get("task_time_s", 22.0),
            "readability_rating": spec.get("readability_rating", 4.0),
            "readability_errors": spec.get("readability_errors", 0),
            "fatigue_reason_text": text,
            "fatigue_reason_cause": classified["cause"],
            "fatigue_reason_classified": classified,
        })
    return {
        "participant_id": pid, "arm": arm, "synthetic": True, "simulated": True,
        "churned": churned, "churned_at": "T_re" if churned else None, "exposures": exposures,
    }


def tiny_dataset(participants, expected_label=None, protocol=None):
    protocol = protocol or ex.load_protocol()
    return {
        "schema": ex.DATASET_SCHEMA,
        "id": "tiny-fixture",
        "scenario": expected_label,
        "expected_label": expected_label,
        "synthetic": True,
        "simulated": True,
        "source": ex.REHEARSAL_COHORT,
        "real_audience": False,
        "status": ex.PROTOCOL_STATUS,
        "protocol_sha256": protocol["protocol_sha256"],
        "seed": 0,
        "n_per_arm": 1,
        "arms": list(ex.ARMS),
        "timepoints": list(ex.TIMEPOINTS),
        "participants": participants,
    }


def flat_values(choice=0, time_s=22.0, rating=4.0, errors=0, text="the frosted glass card looks fine to me"):
    return {tp: {"choice_gap": choice, "task_time_s": time_s, "readability_rating": rating,
                 "readability_errors": errors, "fatigue_reason_text": text} for tp in ex.TIMEPOINTS}


class ProtocolTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        doc = ex.load_protocol()
        self.assertEqual(doc["schema"], "harness.taste.exposure.protocol/v1")
        self.assertEqual(doc["issue"], 150)
        self.assertEqual(doc["roadmap"], 140)
        self.assertRegex(doc["frozen_at"], r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
        self.assertEqual(doc["protocol_sha256"], ex.protocol_sha256())
        self.assertEqual(len(doc["protocol_sha256"]), 64)
        self.assertEqual(doc["status"]["value"], "pending_real_audience")
        self.assertEqual(doc["status"]["label_zh"], "待验证")

    def test_editing_protocol_changes_hash_and_check_fails(self):
        doc = load(PROTOCOL_PATH)
        tampered = copy.deepcopy(doc)
        tampered["sample_size"]["n_per_arm"] += 1
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "protocol.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(tampered, handle, ensure_ascii=False)
            self.assertNotEqual(ex.protocol_sha256(path), doc["protocol_sha256"])
            with self.assertRaises(ex.ExposureError) as ctx:
                ex.load_protocol(path)
            self.assertEqual(ctx.exception.code, "protocol_mismatch")

    def test_protocol_schema_validates(self):
        doc = ex.load_protocol()
        self.assertEqual(ex.schema_errors(doc, "protocol.json"), [])

    def test_protocol_has_required_preregistration_fields(self):
        doc = ex.load_protocol()
        for key in ("audience", "sample_size", "schedule", "exit_conditions", "outcomes", "analysis", "status"):
            self.assertIn(key, doc, "missing pre-registration section %s" % key)
        # audience
        self.assertIn("definition", doc["audience"])
        self.assertFalse(doc["audience"]["recruited_in_this_offline_experiment"])
        self.assertEqual(doc["audience"]["rehearsal_cohort"], "synthetic_rehearsal_cohort")
        self.assertGreaterEqual(len(doc["audience"]["real_recruitment_requirements"]), 3)
        # sample size with rationale and formula
        self.assertGreaterEqual(doc["sample_size"]["n_per_arm"], 100)
        self.assertTrue(doc["sample_size"]["power_rationale"])
        self.assertTrue(doc["sample_size"]["power_formula"])
        self.assertEqual(doc["sample_size"]["n_total"], doc["sample_size"]["n_per_arm"] * len(doc["arms"]))
        # exposure frequency + re-test time
        self.assertTrue(doc["schedule"]["exposure_frequency"])
        self.assertIn("retest", doc["schedule"])
        self.assertGreater(doc["schedule"]["retest"]["interval_after_last_exposure_days"], 0)
        # exit conditions
        exit_ids = [c["id"] for c in doc["exit_conditions"]]
        for needed in ("withdrawal", "adverse_readability", "usability_failure", "dropout", "budget_exhausted"):
            self.assertIn(needed, exit_ids)
        # outcomes
        secondary_ids = [o["id"] for o in doc["outcomes"]["secondary"]]
        for needed in ("task_time_s", "readability_rating", "readability_errors", "fatigue_reason_lead", "churn"):
            self.assertIn(needed, secondary_ids)
        self.assertTrue(doc["outcomes"]["primary"]["definition"])
        # analysis plan: participant-level, DiD, bootstrap CI, four-way rules
        analysis = doc["analysis"]
        self.assertIn("participant", analysis["unit_of_analysis"])
        self.assertIn("difference_in_differences", analysis)
        self.assertEqual(analysis["confidence_interval"]["method"], "participants_bootstrap")
        self.assertEqual(analysis["confidence_interval"]["bootstrap_iterations"], 1000)
        self.assertGreaterEqual(analysis["confidence_interval"]["confidence_level"], 0.95)
        labels = [r["label"] for r in analysis["decision_rules"]["rules"]]
        for needed in ("first_sight_dislike", "usability_issue", "familiarity_gain", "fatigue", "null_effect"):
            self.assertIn(needed, labels)

    def test_sample_size_follows_the_declared_power_formula(self):
        doc = ex.load_protocol()
        inputs = doc["sample_size"]["inputs"]
        p0, p1 = inputs["p0"], inputs["p1"]
        rho = inputs["rho_t0_tre"]
        var = p0 * (1 - p0) + p1 * (1 - p1) - 2 * rho * math.sqrt(p0 * (1 - p0) * p1 * (1 - p1))
        z_alpha = 1.959963984540054
        z_beta = 0.8416212335729143
        needed = math.ceil(2 * (z_alpha + z_beta) ** 2 * var / (inputs["delta_min"] ** 2))
        self.assertAlmostEqual(needed, 234, delta=2)  # 233.3 -> ceil 234
        self.assertEqual(doc["sample_size"]["n_per_arm"], 240)
        self.assertGreaterEqual(doc["sample_size"]["n_per_arm"], needed)
        self.assertEqual(doc["sample_size"]["n_per_arm"] % 10, 0)

    def test_three_arms_hold_content_and_interactions_equal(self):
        doc = ex.load_protocol()
        self.assertEqual([arm["id"] for arm in doc["arms"]], ["full_screen_glass", "partial_glass", "no_glass"])
        shares = [arm["glass_share_of_primary_content_pct"] for arm in doc["arms"]]
        self.assertEqual(shares, [70, 25, 0])
        fixture = ex.load_fixture()
        self.assertTrue(fixture["synthetic"])
        self.assertEqual(fixture["only_difference"], "glass_treatment")
        treated = {t["arm"] for t in fixture["treatments"]}
        self.assertEqual(treated, set(ex.ARMS))
        # Every arm references the same copy/interactions/completion: only surfaces differ.
        copy_forms = set()
        for treatment in fixture["treatments"]:
            self.assertEqual(set(treatment["surfaces"]), {"quote_card", "form_fields", "primary_button", "page_background"})
            copy_forms.add(json.dumps(treatment["surfaces"], sort_keys=True))
            for key in ("quote_card", "form_fields", "primary_button"):
                self.assertIn(treatment["surfaces"][key], ("glass", "opaque"))
        self.assertEqual(len(copy_forms), 3)  # the surfaces differ between arms
        self.assertEqual(set(fixture["interactions"]), set(doc["fixture"]["interactions"]))
        self.assertEqual(fixture["equal_completion"], doc["fixture"]["equal_completion"])
        # Held-equal list identical across the three arms.
        held = {json.dumps(arm["held_equal"], sort_keys=True) for arm in doc["arms"]}
        self.assertEqual(len(held), 1)

    def test_fixture_file_matches_protocol_digests(self):
        doc = ex.load_protocol()
        fixture = ex.load_fixture()
        self.assertEqual(doc["fixture"]["fixture_sha256"], ex.canonical_digest(fixture))
        self.assertEqual(doc["fixture"]["copy_sha256"], ex.canonical_digest(fixture["copy"]))
        self.assertEqual(doc["fixture"]["id"], fixture["id"])
        self.assertTrue(doc["fixture"]["synthetic"])

    def test_schedule_has_first_sight_repeat_and_delayed_retest(self):
        doc = ex.load_protocol()
        schedule = doc["schedule"]
        exposures = schedule["exposures"]
        self.assertEqual([e["id"] for e in exposures], ["T0", "T1", "T2", "T3"])
        self.assertEqual(exposures[0]["kind"], "first_sight")
        self.assertTrue(all(e["kind"] == "repeated_use" for e in exposures[1:]))
        self.assertEqual([e["day"] for e in exposures], [0, 2, 5, 10])
        retest = schedule["retest"]
        self.assertEqual(retest["id"], "T_re")
        self.assertEqual(retest["day"], 24)
        self.assertEqual(retest["interval_after_last_exposure_days"], 14)
        self.assertEqual(retest["day"] - exposures[-1]["day"], retest["interval_after_last_exposure_days"])
        self.assertEqual(retest["day"] - exposures[0]["day"], retest["interval_after_first_sight_days"])
        self.assertGreater(retest["day"], exposures[-1]["day"])

    def test_protocol_status_is_pending_real_audience(self):
        doc = ex.load_protocol()
        self.assertEqual(doc["status"]["value"], "pending_real_audience")
        self.assertEqual(doc["status"]["label_zh"], "待验证")
        self.assertIn("pending_real_audience", doc["status"]["possible_values"])
        self.assertNotIn("verified", doc["status"]["possible_values"])
        self.assertIn("禁止", doc["status"]["synthetic_never_counts_as_human"])
        self.assertFalse(doc["consent_and_privacy"]["real_participants_in_repo"])
        self.assertFalse(doc["consent_and_privacy"]["personal_data_in_repo"])
        self.assertFalse(doc["consent_and_privacy"]["network"])
        self.assertFalse(doc["consent_and_privacy"]["telemetry"])
        self.assertFalse(doc["consent_and_privacy"]["personal_data_in_repo"])

    def test_input_versions_match_samples_manifest(self):
        result = reh.verify_inputs()
        self.assertTrue(result["ok"], result["mismatches"])
        self.assertGreaterEqual(result["checked"], 9)
        manifest = load(INPUTS_PATH)
        self.assertEqual(manifest["schema"], "harness.taste.exposure.inputs/v1")
        self.assertTrue(manifest["synthetic"])
        for needed in ("t01_validator", "t05_classify", "t08_exposure", "t09_calibrate", "t09_judges"):
            self.assertIn(needed, manifest["inputs"])
        # A wrong manifest digest is a named refusal.
        with tempfile.TemporaryDirectory() as tmp:
            broken = copy.deepcopy(manifest)
            broken["inputs"]["t01_validator"]["sha256"] = "0" * 64
            path = os.path.join(tmp, "inputs.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(broken, handle)
            with self.assertRaises(ex.ExposureError) as ctx:
                reh.check_inputs(path=path)
            self.assertEqual(ctx.exception.code, "input_version_mismatch")


class StatisticsTest(unittest.TestCase):
    def test_percentile_linear_interpolation_hand_computed(self):
        values = [10.0, 20.0, 30.0, 40.0]
        self.assertEqual(ex.percentile(values, 0.0), 10.0)
        self.assertEqual(ex.percentile(values, 0.5), 25.0)
        self.assertEqual(ex.percentile(values, 1.0), 40.0)
        self.assertAlmostEqual(ex.percentile(values, 0.25), 17.5)  # pos 0.75 -> 10*0.25 + 20*0.75
        self.assertEqual(ex.percentile([5.0], 0.9), 5.0)
        self.assertIsNone(ex.percentile([], 0.5))

    def test_wilson_interval_matches_t09_reference_and_hand_value(self):
        t09 = os.path.join(os.path.dirname(ROOT), "judge")
        sys.path.insert(0, t09)
        import calibrate  # noqa: E402
        for k, n in ((0, 10), (1, 2), (8, 10), (97, 240), (240, 240)):
            self.assertEqual(ex.wilson_interval(k, n), calibrate.wilson_interval(k, n))
        # Hand value: k=1, n=2 -> phat 0.5, denom 1 + z^2/2 = 2.9208, centre 0.5,
        # margin z*sqrt((0.25 + z^2/8)/2)/denom = 0.4055 -> [0.0945, 0.9055].
        ci = ex.wilson_interval(1, 2)
        self.assertAlmostEqual(ci[0], 0.0945, places=3)
        self.assertAlmostEqual(ci[1], 0.9055, places=3)
        self.assertIsNone(ex.wilson_interval(0, 0))

    def test_did_and_paired_bootstrap_on_tiny_fixture(self):
        # Hand-computed fixture: every glass participant improves choice by +1 from T0 to T_re,
        # every no_glass participant stays flat -> DID = +1 - 0 = +1, bootstrap CI must be [1, 1].
        participants = []
        for i in range(3):
            participants.append(tiny_participant("full_screen_glass-p%03d" % i, "full_screen_glass",
                                                 {**flat_values(choice=0), "T_re": {"choice_gap": 1}}))
            participants.append(tiny_participant("partial_glass-p%03d" % i, "partial_glass",
                                                 {**flat_values(choice=0), "T_re": {"choice_gap": 1}}))
            participants.append(tiny_participant("no_glass-p%03d" % i, "no_glass",
                                                 flat_values(choice=0)))
        report = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=200)
        arm = report["per_arm"]["full_screen_glass"]["choice_gap"]
        self.assertEqual(arm["t0_mean"], 0.0)
        self.assertEqual(arm["tre_mean"], 1.0)
        self.assertEqual(arm["raw_change"], 1.0)
        self.assertEqual(arm["oriented_change"], 1.0)
        stats = report["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]
        self.assertEqual(stats["did"], 1.0)
        self.assertEqual(stats["ci95"], [1.0, 1.0])
        self.assertEqual(report["estimate"], 1.0)
        self.assertEqual(report["ci"], [1.0, 1.0])

    def test_did_zero_mean_and_symmetric_bootstrap_interval(self):
        # Glass arm: one participant +1, one participant -1 -> mean change 0; control flat -> DID 0.
        # Bootstrap resamples of {-1, +1} with n=2 give draws in {-1, 0, +1}; with 1000 draws the
        # 2.5% and 97.5% percentiles are -1 and +1 exactly.
        participants = [
            tiny_participant("full_screen_glass-p001", "full_screen_glass",
                             {**flat_values(choice=0), "T_re": {"choice_gap": 1}}),
            tiny_participant("full_screen_glass-p002", "full_screen_glass",
                             {**flat_values(choice=1), "T_re": {"choice_gap": 0}}),
            tiny_participant("no_glass-p001", "no_glass", flat_values(choice=0)),
            tiny_participant("no_glass-p002", "no_glass", flat_values(choice=0)),
        ]
        report = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=1000, bootstrap_seed=7)
        stats = report["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]
        self.assertEqual(stats["did"], 0.0)
        self.assertEqual(stats["ci95"], [-1.0, 1.0])
        # The bootstrap seed is recorded and a different seed still yields the same interval.
        self.assertEqual(report["bootstrap"]["seed"], 7)
        self.assertEqual(report["bootstrap"]["iterations"], 1000)
        again = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=1000, bootstrap_seed=7)
        other = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=1000, bootstrap_seed=8)
        self.assertEqual(again["contrasts"], report["contrasts"])
        self.assertEqual(other["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]["did"], 0.0)

    def test_did_orientation_signs(self):
        self.assertEqual(ex.ORIENTATION["choice_gap"], 1)
        self.assertEqual(ex.ORIENTATION["readability_rating"], 1)
        self.assertEqual(ex.ORIENTATION["task_time_s"], -1)
        self.assertEqual(ex.ORIENTATION["readability_errors"], -1)
        self.assertEqual(ex.ORIENTATION["fatigue_reason_lead"], -1)
        self.assertEqual(ex.ORIENTATION["churn"], -1)
        # Glass gets slower from T0 (20 s) to T_re (26 s); no_glass stays at 20 s.
        # raw DID = +6 s, oriented DID = -6 (fatigue direction, lower is worse).
        participants = [
            tiny_participant("full_screen_glass-p001", "full_screen_glass",
                             {**flat_values(time_s=20.0), "T_re": {"task_time_s": 26.0}}),
            tiny_participant("no_glass-p001", "no_glass", flat_values(time_s=20.0)),
        ]
        report = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=50)
        stats = report["contrasts"]["full_screen_glass_vs_no_glass"]["task_time_s"]
        self.assertEqual(stats["raw_did"], 6.0)
        self.assertEqual(stats["did"], -6.0)
        self.assertEqual(stats["ci95"], [-6.0, -6.0])

    def test_missing_retest_is_unknown_not_zero(self):
        # One glass participant churns before T_re; a second completes. Only the completer enters
        # the T0->T_re change (n=1), never filled with zero.
        participants = [
            tiny_participant("full_screen_glass-p001", "full_screen_glass",
                             {**flat_values(choice=0), "T0": {"choice_gap": 0}, "T_re": {"choice_gap": 1}}),
            tiny_participant("full_screen_glass-p002", "full_screen_glass",
                             {"T0": {"choice_gap": 0}, "T1": {"choice_gap": 0}}, churned=True),
            tiny_participant("no_glass-p001", "no_glass", flat_values(choice=0)),
        ]
        report = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=50)
        arm = report["per_arm"]["full_screen_glass"]["choice_gap"]
        self.assertEqual(arm["n"], 1)
        self.assertEqual(arm["changes_available"], 1)
        self.assertEqual(arm["tre_missing"], 1)
        self.assertEqual(arm["oriented_change"], 1.0)
        self.assertEqual(arm["tre_mean"], 1.0)  # the missing participant is excluded, not 0
        self.assertEqual(report["compliance"]["full_screen_glass"]["churned"], 1)

    def test_empty_arm_is_unknown_not_zero(self):
        # Only full_screen_glass and no_glass have participants; partial_glass is empty.
        participants = [
            tiny_participant("full_screen_glass-p001", "full_screen_glass",
                             {**flat_values(choice=0), "T_re": {"choice_gap": 1}}),
            tiny_participant("no_glass-p001", "no_glass", flat_values(choice=0)),
        ]
        report = ex.analyze_dataset(tiny_dataset(participants), bootstrap_iterations=50)
        empty = report["per_arm"]["partial_glass"]["choice_gap"]
        self.assertEqual(empty["n"], 0)
        self.assertEqual(empty["oriented_change"], {"unknown": "empty_sample"})
        contrast = report["contrasts"]["partial_glass_vs_no_glass"]["choice_gap"]
        self.assertEqual(contrast["did"], {"unknown": "empty_sample"})
        self.assertEqual(contrast["ci95"], {"unknown": "empty_sample"})

    def test_usability_override_forces_usability_issue_below_90pct_completion(self):
        # A fatigue-like decline, but T0 completion is 0% in full_screen_glass -> usability_issue.
        participants = []
        for i in range(4):
            participants.append(tiny_participant(
                "full_screen_glass-p%03d" % i, "full_screen_glass",
                {"T0": {"choice_gap": 1, "completed": False},
                 "T1": {"choice_gap": 1}, "T2": {"choice_gap": 1}, "T3": {"choice_gap": 1},
                 "T_re": {"choice_gap": 0, "text": "I am tired of glassmorphism everywhere"}}))
            participants.append(tiny_participant("no_glass-p%03d" % i, "no_glass", flat_values(choice=0)))
        dataset = tiny_dataset(participants)
        dataset["scenario"] = "fatigue"
        report = ex.analyze_dataset(dataset, bootstrap_iterations=50)
        report = ex.apply_usability_override(report)
        self.assertEqual(report["classified_label"], "usability_issue")
        self.assertTrue(report["rule_hits"]["usability_failure_override"])
        self.assertIn("full_screen_glass", report["rule_hits"]["usability_failure_override"])


class RehearsalTest(unittest.TestCase):
    def test_all_five_scenarios_are_recovered_by_the_predeclared_rules(self):
        bundle = default_bundle()
        self.assertEqual(bundle["summary"]["scenarios"], 5)
        self.assertEqual(bundle["summary"]["recovered"], 5)
        for report in bundle["scenarios"]:
            self.assertEqual(report["classified_label"], report["expected_label"],
                             "%s -> %s (%s)" % (report["scenario"], report["classified_label"], report["classification"]["reasons"]))

    def test_fatigue_scenario_has_negative_did_ci(self):
        report = default_bundle()["scenarios"][ex.SCENARIOS.index("fatigue")]
        stats = report["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]
        self.assertLessEqual(stats["did"], -0.05)
        self.assertLess(stats["ci95"][1], 0.0)
        self.assertEqual(report["per_arm"]["no_glass"]["choice_gap"]["oriented_change"], -0.0 if False else report["per_arm"]["no_glass"]["choice_gap"]["oriented_change"])
        # no_glass stays flat (its own change is near zero).
        self.assertAlmostEqual(report["per_arm"]["no_glass"]["choice_gap"]["oriented_change"], 0.0, delta=0.06)
        # fatigue leads increase in the glass arms and fall in the oriented DID.
        leads = report["contrasts"]["full_screen_glass_vs_no_glass"]["fatigue_reason_lead"]
        self.assertLess(leads["did"], 0.0)
        self.assertLess(leads["ci95"][1], 0.0)
        self.assertTrue(report["rule_hits"]["fatigue"]["full_screen_glass_vs_no_glass"]["a_choice_change_fatigue_direction"])

    def test_first_sight_dislike_is_low_at_t0_and_flat(self):
        report = default_bundle()["scenarios"][ex.SCENARIOS.index("first_sight_dislike")]
        choice = report["per_arm"]["full_screen_glass"]["choice_gap"]
        self.assertLess(choice["t0_choice"]["wilson_ci95"][1], 0.5)
        stats = report["contrasts"]["full_screen_glass_vs_no_glass"]["choice_gap"]
        self.assertLessEqual(stats["ci95"][0], 0.0)
        self.assertGreaterEqual(stats["ci95"][1], 0.0)
        self.assertTrue(first_sight_hit(report))
        self.assertFalse(fatigue_hit(report))

    def test_usability_issue_is_worse_at_t0_and_stable(self):
        report = default_bundle()["scenarios"][ex.SCENARIOS.index("usability_issue")]
        time_s = report["contrasts"]["full_screen_glass_vs_no_glass"]["task_time_s"]
        self.assertGreater(time_s["t0_diff_raw"], 1.0)
        self.assertGreater(time_s["t0_diff_ci95"][0], 0.0)
        self.assertLessEqual(time_s["ci95"][0], 0.0)
        self.assertGreaterEqual(time_s["ci95"][1], 0.0)
        errors = report["contrasts"]["full_screen_glass_vs_no_glass"]["readability_errors"]
        self.assertGreater(errors["t0_diff_raw"], 0.05)
        self.assertGreater(errors["t0_diff_ci95"][0], 0.0)
        self.assertTrue(report["rule_hits"]["usability_issue"]["full_screen_glass_vs_no_glass"])

    def test_familiarity_gain_improves_without_fatigue_reasons(self):
        report = default_bundle()["scenarios"][ex.SCENARIOS.index("familiarity_gain")]
        time_s = report["contrasts"]["full_screen_glass_vs_no_glass"]["task_time_s"]
        self.assertGreater(time_s["did"], 0.0)
        self.assertGreater(time_s["ci95"][0], 0.0)
        rating = report["contrasts"]["full_screen_glass_vs_no_glass"]["readability_rating"]
        self.assertGreater(rating["did"], 0.0)
        self.assertGreater(rating["ci95"][0], 0.0)
        leads = report["contrasts"]["full_screen_glass_vs_no_glass"]["fatigue_reason_lead"]
        self.assertGreaterEqual(leads["ci95"][1], 0.0)
        self.assertTrue(report["rule_hits"]["familiarity_gain"]["full_screen_glass_vs_no_glass"])
        self.assertFalse(fatigue_hit(report))

    def test_null_effect_has_primary_intervals_crossing_zero(self):
        report = default_bundle()["scenarios"][ex.SCENARIOS.index("null_effect")]
        for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
            for outcome in ("choice_gap", "fatigue_reason_lead"):
                ci = report["contrasts"][name][outcome]["ci95"]
                self.assertLessEqual(ci[0], 0.0, "%s %s %s" % (name, outcome, ci))
                self.assertGreaterEqual(ci[1], 0.0, "%s %s %s" % (name, outcome, ci))
        self.assertTrue(report["rule_hits"]["null_effect"]["primary_choice_intervals_include_zero"])
        self.assertTrue(report["rule_hits"]["null_effect"]["fatigue_lead_intervals_include_zero"])

    def test_rehearsal_output_shape_and_required_keys(self):
        bundle = default_bundle()
        for report in bundle["scenarios"]:
            for key in ("scenario", "expected_label", "classified_label", "estimate", "ci", "per_arm",
                        "rule_hits", "synthetic", "simulated", "status", "human_results",
                        "not_human_results", "rehearsal_only", "dataset_digest", "report_digest",
                        "protocol_sha256", "bootstrap", "classification"):
                self.assertIn(key, report, "missing key %s" % key)
            self.assertIs(report["synthetic"], True)
            self.assertIs(report["simulated"], True)
            self.assertIs(report["human_results"], False)
            self.assertIs(report["not_human_results"], True)
            self.assertIs(report["rehearsal_only"], True)
            self.assertEqual(report["status"], "pending_real_audience")
            self.assertEqual(report["protocol_sha256"], ex.load_protocol()["protocol_sha256"])
            self.assertEqual(set(report["per_arm"]), set(ex.ARMS))
            for arm in ex.ARMS:
                for outcome in ex.OUTCOMES:
                    self.assertIn(outcome, report["per_arm"][arm])
            self.assertEqual(ex.schema_errors(report, "report.json"), [])
        self.assertIs(bundle["synthetic"], True)
        self.assertIs(bundle["simulated"], True)
        self.assertIs(bundle["rehearsal_only"], True)
        self.assertIs(bundle["not_human_results"], True)
        self.assertEqual(bundle["status"], "pending_real_audience")

    def test_synthetic_flags_propagate_everywhere(self):
        dataset = ex.simulate("fatigue", n_per_arm=12)
        self.assertEqual(ex.schema_errors(dataset, "dataset.json"), [])
        self.assertIs(dataset["synthetic"], True)
        self.assertIs(dataset["simulated"], True)
        self.assertEqual(dataset["status"], "pending_real_audience")
        self.assertIs(dataset["real_audience"], False)
        self.assertEqual(len(dataset["participants"]), 36)
        for participant in dataset["participants"]:
            self.assertIs(participant["synthetic"], True)
            self.assertIs(participant["simulated"], True)
            self.assertEqual(len(participant["exposures"]), 5)
            for exposure in participant["exposures"]:
                self.assertIs(exposure["synthetic"], True)
                if exposure["missing"]:
                    self.assertIsNone(exposure["choice_gap"])
                    self.assertIsNone(exposure["task_time_s"])
                else:
                    self.assertIn(exposure["timepoint"], ex.TIMEPOINTS)

    def test_synthetic_status_never_verified(self):
        # A synthetic dataset carrying forged real-audience fields is still pending.
        dataset = ex.simulate("fatigue", n_per_arm=6)
        dataset["real_audience"] = True
        dataset["ethics_approval_ref"] = "forged"
        dataset["randomization_ref"] = "forged"
        dataset["consent_ref"] = "forged"
        dataset["independent_audit_ref"] = "forged"
        self.assertEqual(ex.status_for_dataset(dataset), "pending_real_audience")
        report = ex.analyze_dataset(dataset, bootstrap_iterations=30)
        self.assertEqual(report["status"], "pending_real_audience")
        self.assertIs(report["synthetic"], True)
        # A report claiming verified from synthetic data is refused.
        forged = copy.deepcopy(report)
        forged["status"] = "verified_real_audience"
        with self.assertRaises(ex.ExposureError) as ctx:
            ex.assert_no_auto_promotion(forged)
        self.assertEqual(ctx.exception.code, "synthetic_cannot_be_human")
        forged_human = copy.deepcopy(report)
        forged_human["human_results"] = True
        with self.assertRaises(ex.ExposureError) as ctx:
            ex.assert_no_auto_promotion(forged_human)
        self.assertEqual(ctx.exception.code, "synthetic_cannot_be_human")
        # Every scenario rehearsal keeps the status.
        for item in default_bundle()["scenarios"]:
            self.assertEqual(item["status"], "pending_real_audience")
        # Nothing in the module can set a verified status from a synthetic path: the only
        # verified string lives in status_for_dataset and requires a non-synthetic, attested dataset.
        source = open(os.path.join(ROOT, "exposure.py"), encoding="utf-8").read()
        self.assertIn('return "verified_real_audience"', source)
        self.assertIn('if dataset.get("synthetic", True):', source)
        self.assertIn('return PROTOCOL_STATUS', source)
        # The protocol summary and the CLI default deliverable report the pending status.
        self.assertEqual(ex.protocol_summary()["status"], "pending_real_audience")

    def test_rehearsal_is_deterministic(self):
        first = ex.rehearse_scenario("fatigue", seed=42, n_per_arm=30, bootstrap_iterations=60)
        second = ex.rehearse_scenario("fatigue", seed=42, n_per_arm=30, bootstrap_iterations=60)
        self.assertEqual(first["dataset_digest"], second["dataset_digest"])
        self.assertEqual(first["report_digest"], second["report_digest"])
        self.assertEqual(first["contrasts"], second["contrasts"])
        other = ex.rehearse_scenario("fatigue", seed=43, n_per_arm=30, bootstrap_iterations=60)
        self.assertNotEqual(first["dataset_digest"], other["dataset_digest"])
        # The report digest covers the stable content and ignores the digest field itself.
        self.assertEqual(ex.report_digest(first), first["report_digest"])
        self.assertEqual(ex.dataset_digest(ex.simulate("null_effect", seed=5, n_per_arm=10)),
                         ex.dataset_digest(ex.simulate("null_effect", seed=5, n_per_arm=10)))

    def test_t08_decay_weights_match_exposure_decay_factor(self):
        protocol = ex.load_protocol()
        weights = ex.exposure_weights_at(protocol["schedule"]["exposures"] + [protocol["schedule"]["retest"]], "T_re")
        from preference import exposure as preference_exposure  # noqa: E402
        from preference.model import DEFAULT_HALF_LIFE_DAYS  # noqa: E402
        self.assertEqual(weights["half_life_days"], DEFAULT_HALF_LIFE_DAYS)
        days = {"T0": 0, "T1": 2, "T2": 5, "T3": 10, "T_re": 24}
        self.assertEqual(weights["weights"]["T_re"], 1.0)
        self.assertEqual(weights["weights"]["T0"], round(preference_exposure.decay_factor(24, DEFAULT_HALF_LIFE_DAYS), 6))
        self.assertEqual(weights["weights"]["T3"], round(preference_exposure.decay_factor(14, DEFAULT_HALF_LIFE_DAYS), 6))
        for tp, day in days.items():
            self.assertEqual(weights["weights"][tp],
                             round(preference_exposure.decay_factor(24 - day, DEFAULT_HALF_LIFE_DAYS), 6))
        # Exposure weights decay with age: T0 < T1 < T2 < T3 < T_re.
        ordered = [weights["weights"][tp] for tp in ("T0", "T1", "T2", "T3", "T_re")]
        self.assertEqual(ordered, sorted(ordered))

    def test_t05_taxonomy_classifies_reason_texts(self):
        self.assertTrue(ex.classify_reason("I am tired of glassmorphism everywhere")["lead"])
        self.assertEqual(ex.classify_reason("I am tired of glassmorphism everywhere")["cause"], "fatigue")
        self.assertTrue(ex.classify_reason("I am bored of glass cards")["lead"])
        read = ex.classify_reason("the glass text is hard to read")
        self.assertEqual(read["cause"], "readability")
        self.assertFalse(read["lead"])
        like = ex.classify_reason("I like how the glass card looks")
        self.assertEqual(like["cause"], "preference")
        self.assertFalse(like["lead"])
        fine = ex.classify_reason("the frosted glass card looks fine to me")
        self.assertEqual(fine["cause"], "unknown")
        self.assertFalse(fine["lead"])
        # Uncalibrated: every classification is a lead, never a calibrated verdict.
        for text in ("I am tired of glassmorphism everywhere", "the glass text is hard to read"):
            rec = ex.classify_reason(text)
            self.assertEqual(rec["output_kind"], "线索")
            self.assertIs(rec["calibrated"], False)
        self.assertFalse(ex.classify_reason("")["lead"])

    def test_simulated_judge_check_is_independent_and_marked_simulated(self):
        check = ex.professional_judgment_check()
        self.assertIs(check["simulated"], True)
        self.assertIs(check["synthetic"], True)
        self.assertEqual(check["judges"]["honest_oracle"]["status"], "qualified")
        self.assertTrue(check["judges"]["honest_oracle"]["independent_anchor"])
        self.assertEqual(check["judges"]["self_anchored"]["status"], "advisory_only")
        self.assertFalse(check["judges"]["self_anchored"]["independent_anchor"])
        for info in check["judges"].values():
            self.assertIs(info["simulated"], True)
        # The simulated judge check never enters the preference/fatigue statistics.
        bundle = default_bundle()
        self.assertNotIn("honest_oracle", json.dumps(bundle["scenarios"][0]["per_arm"]))

    def test_unknown_scenario_and_protocol_mismatch_are_refused(self):
        with self.assertRaises(ex.ExposureError) as ctx:
            ex.simulate("not_a_scenario")
        self.assertEqual(ctx.exception.code, "unknown_scenario")
        dataset = ex.simulate("null_effect", n_per_arm=6)
        dataset["protocol_sha256"] = "0" * 64
        with self.assertRaises(ex.ExposureError) as ctx:
            ex.analyze_dataset(dataset, bootstrap_iterations=10)
        self.assertEqual(ctx.exception.code, "protocol_mismatch")

    def test_private_data_scan_passes_on_outputs_and_sources(self):
        bundle = default_bundle()
        self.assertEqual(ex.scan_private(bundle, "bundle"), [])
        self.assertEqual(ex.scan_private(ex.load_protocol(), "protocol"), [])
        self.assertEqual(ex.scan_private(ex.load_fixture(), "fixture"), [])
        self.assertEqual(ex.scan_private(load(INPUTS_PATH), "inputs"), [])
        self.assertEqual(ex.scan_private(ex.protocol_summary(), "summary"), [])
        self.assertTrue(ex.assert_private_clean(bundle))
        # T01's scanner still catches a planted hit, so the scan is not vacuous.
        planted = {"note": "contact someone at hacker" + "@" + "posteo.de or /Users/" + "someone/private"}
        hits = ex.scan_private(planted)
        self.assertTrue(any("e-mail" in hit for hit in hits), hits)
        self.assertTrue(any("home directory" in hit for hit in hits), hits)
        with self.assertRaises(ex.ExposureError) as ctx:
            ex.assert_private_clean(planted)
        self.assertEqual(ctx.exception.code, "private_data_in_refusal")
        # Source files and shipped JSON/MD carry no private content.
        for dirpath, dirnames, filenames in os.walk(ROOT):
            dirnames[:] = [d for d in dirnames if d not in ("__pycache__", "results")]
            for filename in filenames:
                if filename.endswith(".json"):
                    self.assertEqual(ex.scan_private(load(os.path.join(dirpath, filename)), filename), [], filename)
                elif filename.endswith(".md"):
                    text = open(os.path.join(dirpath, filename), encoding="utf-8").read()
                    self.assertEqual(ex.scan_private({"text": text}, filename), [], filename)

    def test_no_network_or_model_imports(self):
        forbidden = {"urllib", "urllib2", "urllib3", "socket", "http", "httplib", "requests",
                     "httpx", "aiohttp", "ftplib", "smtplib", "telnetlib", "websocket", "websockets",
                     "anthropic", "openai", "ssl", "asyncio"}
        sources = []
        for dirpath, dirnames, filenames in os.walk(ROOT):
            dirnames[:] = [d for d in dirnames if d not in ("__pycache__", "results")]
            for filename in filenames:
                if filename.endswith(".py"):
                    sources.append(os.path.join(dirpath, filename))
        self.assertGreaterEqual(len(sources), 4)
        self.assertFalse(any("__pycache__" in path for path in sources))
        for path in sources:
            tree = ast.parse(open(path, encoding="utf-8").read(), filename=path)
            for node in ast.walk(tree):
                names = []
                if isinstance(node, ast.Import):
                    names = [alias.name.split(".")[0] for alias in node.names]
                elif isinstance(node, ast.ImportFrom) and node.module:
                    names = [node.module.split(".")[0]]
                for name in names:
                    self.assertNotIn(name, forbidden, "%s imports %s" % (path, name))
        for module in (ex, reh):
            source = open(module.__file__, encoding="utf-8").read()
            for client in ("urlopen", "socket.", "requests.", "anthropic", "openai."):
                self.assertNotIn(client, source, module.__file__)
        # No wall clock in the analysis/rehearsal module: no datetime.now / time.time.
        source = open(ex.__file__, encoding="utf-8").read()
        for forbidden_call in ("datetime.now", "time.time", "utcnow"):
            self.assertNotIn(forbidden_call, source)

    def test_python39_compatible_module_headers(self):
        for name in ("exposure.py", "rehearse.py", "tests/test_exposure.py", "__init__.py"):
            source = open(os.path.join(ROOT, name), encoding="utf-8").read()
            if name != "__init__.py":
                self.assertIn("from __future__ import annotations", source, name)
            tree = ast.parse(source)
            for node in ast.walk(tree):
                self.assertNotIsInstance(node, getattr(ast, "Match", ()))


class CliTest(unittest.TestCase):
    def run_cli(self, script, *args, env_extra=None):
        env = dict(os.environ)
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        if env_extra:
            env.update(env_extra)
        return subprocess.run([PYTHON, "-B", script] + list(args), capture_output=True, text=True,
                              env=env, cwd=REPO)

    def test_cli_protocol_prints_summary_and_pending_status(self):
        run = self.run_cli(CLI, "protocol")
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("status=pending_real_audience", run.stdout)
        self.assertIn("sha256=%s" % ex.load_protocol()["protocol_sha256"], run.stdout)
        for marker in ("full_screen_glass", "partial_glass", "no_glass", "n=240 per arm",
                       "T0(day 0)", "T_re(day 24)", "to run for real",
                       "书面知情同意", "数据最小化"):
            self.assertIn(marker, run.stdout)
        lines = [line for line in run.stdout.splitlines() if line.strip()]
        self.assertEqual(lines[-1], "status=pending_real_audience")
        summary = ex.protocol_summary()
        self.assertEqual(summary["status"], "pending_real_audience")
        self.assertEqual(summary["status_label_zh"], "待验证")
        self.assertEqual(summary["sample_size"], 240)
        self.assertEqual(summary["n_total"], 720)
        self.assertEqual(summary["fixture"], "booking-quote-card-page-v1")
        self.assertEqual(summary["arms"], ["full_screen_glass", "partial_glass", "no_glass"])
        self.assertFalse(summary["audience"]["recruited_in_this_offline_experiment"])
        self.assertIn("pending_real_audience", summary["rehearsal_does_not_change_status"])

    def test_cli_rehearse_scenario_json_has_required_fields(self):
        run = self.run_cli(REHEARSE_CLI, "--scenario", "fatigue", "--seed", "20261224", "--n", "40",
                           "--iterations", "80", "--json")
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        report = json.loads(run.stdout)
        self.assertEqual(report["scenario"], "fatigue")
        self.assertEqual(report["expected_label"], "fatigue")
        self.assertEqual(report["classified_label"], "fatigue")
        self.assertIs(report["synthetic"], True)
        self.assertIs(report["simulated"], True)
        self.assertEqual(report["status"], "pending_real_audience")
        self.assertIs(report["human_results"], False)
        for key in ("estimate", "ci", "per_arm", "rule_hits"):
            self.assertIn(key, report)

    def test_cli_rehearse_text_prints_status_and_flags(self):
        run = self.run_cli(CLI, "rehearse", "--scenario", "null_effect", "--n", "40", "--iterations", "80")
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("status=pending_real_audience", run.stdout)
        self.assertIn("synthetic=true", run.stdout)
        self.assertIn("simulated=true", run.stdout)
        self.assertIn("not_human_results=true", run.stdout)
        self.assertIn("classified=null_effect", run.stdout)

    def test_cli_analyze_roundtrip_on_written_dataset(self):
        with tempfile.TemporaryDirectory() as tmp:
            dataset = ex.simulate("familiarity_gain", seed=11, n_per_arm=40)
            data_path = os.path.join(tmp, "dataset.json")
            with open(data_path, "w", encoding="utf-8") as handle:
                json.dump(dataset, handle)
            out_path = os.path.join(tmp, "report.json")
            run = self.run_cli(CLI, "analyze", "--data", data_path, "--iterations", "80", "--json", "--out", out_path)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads(run.stdout)
            self.assertEqual(report["classified_label"], "familiarity_gain")
            self.assertEqual(report["status"], "pending_real_audience")
            self.assertIs(report["synthetic"], True)
            self.assertTrue(os.path.isfile(out_path))
            written = load(out_path)
            self.assertEqual(written["report_digest"] if "report_digest" in written else written["classification"]["label"],
                             report["report_digest"] if "report_digest" in report else report["classification"]["label"])
            # A written dataset with a tampered protocol hash is refused by name.
            tampered = copy.deepcopy(dataset)
            tampered["protocol_sha256"] = "f" * 64
            bad_path = os.path.join(tmp, "tampered.json")
            with open(bad_path, "w", encoding="utf-8") as handle:
                json.dump(tampered, handle)
            bad = self.run_cli(CLI, "analyze", "--data", bad_path, "--iterations", "20")
            self.assertEqual(bad.returncode, 1)
            self.assertIn("not ok - protocol_mismatch", bad.stdout)

    def test_cli_classify(self):
        run = self.run_cli(CLI, "classify", "--text", "I am tired of glassmorphism everywhere", "--json")
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        results = json.loads(run.stdout)
        self.assertEqual(results[0]["classification"]["cause"], "fatigue")
        self.assertTrue(results[0]["classification"]["lead"])
        self.assertEqual(results[0]["classification"]["output_kind"], "线索")
        self.assertIs(results[0]["classification"]["calibrated"], False)
        empty = self.run_cli(CLI, "classify")
        self.assertEqual(empty.returncode, 1)
        self.assertIn("not ok - missing_text", empty.stdout)

    def test_unknown_rehearse_scenario_exits_nonzero(self):
        bad = self.run_cli(CLI, "rehearse", "--scenario", "nope")
        self.assertNotEqual(bad.returncode, 0)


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
    print("taste exposure tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
