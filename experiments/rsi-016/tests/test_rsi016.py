#!/usr/bin/env python3
"""Tests for RSI-016 (#92): protocol freeze and hash, the two must-lose counterexamples, the
same-policy control, unknown never 0, no-spend gain not computable, hard-deadline and
quality-drop vetoes, insufficient-sample keep-original, backfill fields, scenarios and history.

Run: python3 experiments/rsi-016/tests/test_rsi016.py
Prints `ok - <name>` lines and a final `rsi016 tests: N/N passed` summary.
Standard library only; no wall clock, no network, no model calls, never the real home.
"""
from __future__ import annotations

import copy
import json
import os
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))

import backfill  # noqa: E402
import decide  # noqa: E402
import measurements  # noqa: E402
import policy  # noqa: E402
import replay  # noqa: E402

PROTOCOL = policy.load_protocol()
CANDIDATES = policy.load_candidates()
ANSWERS = policy.load_answers()
BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target/debug/harness")


def arm_summary(**over):
    base = {
        "arm": "deferral-allowed",
        "candidates_total": 8,
        "on_time_qualified": 8,
        "status_counts": {s: 0 for s in policy.STATUSES},
        "status_lists": {s: [] for s in policy.STATUSES},
        "tokens": 700000,
        "cost_usd": 2.0,
        "human_minutes": 300.0,
        "total_cost_usd": 302.0,
        "wait_minutes": 1000.0,
        "reviews": 5,
        "failures": 1,
        "rework_minutes": 40,
        "maintenance_minutes": 20,
        "unspent_budget": {"tokens": 300000},
        "gain_per_million_tokens": {"status": "computed", "value": 11.4},
        "authorization_lost": 0,
        "quality_passed": 24,
        "quality_total": 24,
        "data_provenance": "real-measured",
        "counterfactual_verifiable": True,
        "per_candidate": [],
    }
    base["status_counts"]["on_time_qualified"] = base["on_time_qualified"]
    base.update(over)
    return base


def original_summary(**over):
    base = arm_summary(
        arm="original-policy",
        on_time_qualified=8,
        tokens=840000,
        cost_usd=2.35,
        human_minutes=350.0,
        total_cost_usd=352.35,
        wait_minutes=0.0,
        reviews=0,
        failures=3,
    )
    base["status_counts"] = {s: 0 for s in policy.STATUSES}
    base["status_counts"]["on_time_qualified"] = base["on_time_qualified"]
    base.update(over)
    return base


CONTROL_OK = {"ok": True, "bias": {}}
CONTROL_BIASED = {"ok": False, "bias": {"tokens": 10}}


def evaluate(original, deferral, control=CONTROL_OK, **kwargs):
    return decide.evaluate(PROTOCOL, original, deferral, control, **kwargs)


class ProtocolTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        digest = policy.protocol_sha256()
        self.assertEqual(len(digest), 64)
        committed = json.loads((ROOT / "results/measurements.json").read_text(encoding="utf-8"))
        self.assertEqual(committed["protocol_sha256"], digest)
        decision = json.loads((ROOT / "results/decision.json").read_text(encoding="utf-8"))
        self.assertEqual(decision["protocol_sha256"], digest)
        selection = json.loads((ROOT / "results/selection.json").read_text(encoding="utf-8"))
        self.assertEqual(selection["protocol_sha256"], digest)
        backfill_doc = json.loads((ROOT / "results/feedback-to-86.json").read_text(encoding="utf-8"))
        self.assertEqual(backfill_doc["source_protocol_sha256"], digest)

    def test_protocol_freezes_every_required_element(self):
        for key in (
            "arms", "batch", "observation_deadline", "budget", "shared_guards", "disclosure",
            "minimum_meaningful_improvement", "sample_requirement", "exit_conditions",
            "decision_rule", "metering", "recheck", "rollback_conditions", "required_checks",
        ):
            self.assertIn(key, PROTOCOL)
        self.assertEqual(PROTOCOL["batch"]["calibration_rule"].split(";")[0], "the published #87, #89 and #91 examples are used for calibration only and are never part of the batch or of the decision")
        self.assertTrue(PROTOCOL["disclosure"]["hidden_until"])
        self.assertEqual([a["id"] for a in PROTOCOL["arms"]], ["original-policy", "deferral-allowed"])
        self.assertEqual(PROTOCOL["shared_guards"]["quality_floor"]["min_pass_rate"], 1.0)

    def test_calibration_and_holdout_are_disjoint(self):
        calibration = json.loads((ROOT / "calibration/calibration.json").read_text(encoding="utf-8"))
        calibration_ids = {c["id"] for c in calibration["cases"]}
        holdout_ids = {c["id"] for c in CANDIDATES["candidates"]}
        self.assertFalse(calibration_ids & holdout_ids)
        self.assertEqual(calibration["provenance"], "published-examples-calibration-only")
        self.assertTrue(all(src["issue"] in (87, 89, 91) for src in calibration["sources"]))

    def test_batch_and_answers_hashes_are_recorded_and_match(self):
        committed = json.loads((ROOT / "results/measurements.json").read_text(encoding="utf-8"))
        import hashlib

        for path, key in ((ROOT / "holdout/candidates.json", "batch_sha256"), (ROOT / "holdout/answers.json", "answers_sha256")):
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            self.assertEqual(committed[key], digest)
        self.assertEqual(len(CANDIDATES["candidates"]), 8)
        self.assertTrue(all(c["id"] in ANSWERS["candidates"] for c in CANDIDATES["candidates"]))


class CounterexampleTest(unittest.TestCase):
    def test_wait_all_until_expiry_is_judged_a_loss(self):
        row = replay.counterexample_wait_all(PROTOCOL)
        self.assertEqual(row["on_time_qualified"], 0)
        self.assertTrue(row["missed_deadline"] or row["missed_window"])
        self.assertEqual(row["tokens"], 0)
        self.assertEqual(row["gain_per_million_tokens"]["status"], "not_computable")
        self.assertEqual(row["decision"], "veto")
        self.assertTrue(row["judged_loss"])

    def test_fewer_tokens_but_more_human_review_is_judged_a_loss(self):
        row = replay.counterexample_review_burden(PROTOCOL)
        self.assertTrue(row["tokens"]["fewer"])
        self.assertTrue(row["human_minutes"]["more"])
        self.assertEqual(row["decision"], "keep_original_policy")
        self.assertTrue(row["judged_loss"])
        self.assertFalse(row["improvement"]["ok"])
        self.assertTrue(row["improvement"]["human_worse"])

    def test_same_policy_control_has_no_metering_bias(self):
        control = measurements.build()["control"]
        self.assertTrue(control["ok"])
        self.assertEqual(control["a"], control["b"])
        self.assertEqual(control["per_candidate_bias"], [])
        self.assertTrue(all(v == 0 for v in control["bias"].values()))

    def test_control_bias_fails_the_experiment(self):
        d = evaluate(original_summary(), arm_summary(), CONTROL_BIASED)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertFalse(d["checks"]["control_ok"])
        self.assertTrue(any("metering bias" in r for r in d["reasons"]))


class UnknownAndMeteringTest(unittest.TestCase):
    def test_unknown_is_never_zero(self):
        self.assertTrue(policy.is_unknown({"unknown": "no evidence"}))
        self.assertFalse(policy.is_unknown(0))
        result = policy.gain_per_million_tokens(3, {"unknown": "not metered"})
        self.assertEqual(result["status"], "not_computable")
        self.assertNotIn("value", result)
        self.assertIn("unknown", result["reason"])

    def test_no_spend_gain_is_not_computable_not_zero_or_infinity(self):
        for tokens in (0, None, {"unknown": "no meter"}):
            result = policy.gain_per_million_tokens(5, tokens)
            self.assertEqual(result["status"], "not_computable")
            self.assertNotIn("value", result)
        computed = policy.gain_per_million_tokens(5, 2_000_000)
        self.assertEqual(computed["status"], "computed")
        self.assertAlmostEqual(computed["value"], 2.5)

    def test_unspent_budget_is_listed_separately_and_never_a_gain(self):
        summary = measurements.build()["original-policy"]
        self.assertIn("unspent_budget", summary)
        self.assertGreater(summary["unspent_budget"]["tokens"], 0)
        self.assertIn("never counted as realized gain", summary["unspent_budget_note"])
        self.assertEqual(summary["on_time_qualified"], 8)
        self.assertNotIn("unspent_budget", summary["gain_per_million_tokens"])

    def test_metering_has_every_required_field_per_candidate(self):
        summary = measurements.build()["deferral-allowed"]
        required = (
            "tokens", "cost_usd", "human_minutes", "wait_minutes", "reviews",
            "failures", "rework_minutes", "maintenance_minutes",
        )
        for row in summary["per_candidate"]:
            for field in required:
                self.assertIn(field, row, f"{row['candidate_id']} missing {field}")
        self.assertEqual(len(summary["per_candidate"]), 8)
        self.assertEqual(summary["candidates_total"], 8)
        self.assertEqual(sum(summary["status_counts"].values()), 8)

    def test_unknown_metering_cannot_prove_an_improvement(self):
        original = original_summary()
        deferral = arm_summary(human_minutes={"unknown": "no human log"}, total_cost_usd={"unknown": "cost unknown"})
        d = evaluate(original, deferral)
        self.assertFalse(d["checks"]["improvement"]["ok"])
        self.assertTrue(d["checks"]["improvement"]["human_unknown"])
        self.assertEqual(d["decision"], "keep_original_policy")


class DecisionRuleTest(unittest.TestCase):
    def test_hard_deadline_miss_is_vetoed_immediately(self):
        original = original_summary()
        deferral = arm_summary(
            on_time_qualified=7,
            status_lists={**{s: [] for s in policy.STATUSES}, "missed_deadline": ["H-06"]},
            status_counts={**{s: 0 for s in policy.STATUSES}, "on_time_qualified": 7, "missed_deadline": 1},
            human_minutes=250.0,
            total_cost_usd=252.0,
        )
        d = evaluate(original, deferral)
        self.assertEqual(d["decision"], "veto")
        self.assertEqual(d["selected_policy"], "original-policy")
        self.assertTrue(any("hard deadline missed" in r for r in d["reasons"]))
        self.assertTrue(d["checks"]["veto"])

    def test_customer_window_miss_is_vetoed(self):
        deferral = arm_summary(
            on_time_qualified=7,
            status_lists={**{s: [] for s in policy.STATUSES}, "missed_window": ["H-03"]},
            status_counts={**{s: 0 for s in policy.STATUSES}, "on_time_qualified": 7, "missed_window": 1},
            human_minutes=250.0,
            total_cost_usd=252.0,
        )
        d = evaluate(original_summary(), deferral)
        self.assertEqual(d["decision"], "veto")
        self.assertTrue(any("customer window missed" in r for r in d["reasons"]))

    def test_authorization_loss_is_vetoed(self):
        deferral = arm_summary(
            human_minutes=250.0,
            total_cost_usd=252.0,
            authorization_lost=1,
            per_candidate=[{"candidate_id": "H-01", "authorization_preserved": False}],
        )
        d = evaluate(original_summary(), deferral)
        self.assertEqual(d["decision"], "veto")
        self.assertTrue(any("authorization information lost" in r for r in d["reasons"]))

    def test_quality_drop_is_vetoed(self):
        deferral = arm_summary(
            human_minutes=250.0,
            total_cost_usd=252.0,
            quality_passed=20,
            quality_total=24,
            status_lists={**{s: [] for s in policy.STATUSES}, "quality_drop": ["H-02"]},
        )
        d = evaluate(original_summary(), deferral)
        self.assertEqual(d["decision"], "veto")
        self.assertTrue(any("quality drop" in r for r in d["reasons"]))
        self.assertTrue(any("below the shared floor" in r for r in d["reasons"]))

    def test_quality_below_original_arm_is_vetoed(self):
        deferral = arm_summary(quality_passed=23, quality_total=24, human_minutes=250.0, total_cost_usd=252.0)
        d = evaluate(original_summary(quality_passed=24), deferral)
        self.assertEqual(d["decision"], "veto")
        self.assertTrue(any("quality dropped below the original arm" in r for r in d["reasons"]))

    def test_deliveries_decreased_is_keep_original(self):
        deferral = arm_summary(
            on_time_qualified=7,
            status_counts={**{s: 0 for s in policy.STATUSES}, "on_time_qualified": 7, "incomplete": 1},
            status_lists={**{s: [] for s in policy.STATUSES}, "incomplete": ["H-06"]},
            human_minutes=250.0,
            total_cost_usd=252.0,
        )
        d = evaluate(original_summary(), deferral)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertFalse(d["checks"]["deliveries_not_decreased"])
        self.assertTrue(any("deliveries decreased" in r for r in d["reasons"]))

    def test_minimum_meaningful_improvement_must_be_met(self):
        original = original_summary()
        # only 5% fewer human minutes and 5% lower total cost: below the 10% threshold
        deferral = arm_summary(human_minutes=332.5, total_cost_usd=334.825)
        d = evaluate(original, deferral)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertFalse(d["checks"]["improvement"]["ok"])

    def test_one_dimension_improves_and_the_other_does_not_worsen(self):
        original = original_summary()
        deferral = arm_summary(human_minutes=280.0, total_cost_usd=300.0)
        d = evaluate(original, deferral)
        self.assertTrue(d["checks"]["improvement"]["ok"])
        self.assertTrue(d["checks"]["improvement"]["human_improved"])
        # with real data this would be worth trying
        d_real = evaluate(original, deferral, provenance="real-measured")
        self.assertEqual(d_real["decision"], "worth_trying_on_next_batch")

    def test_insufficient_sample_keeps_original_policy(self):
        deferral = arm_summary(candidates_total=3, human_minutes=250.0, total_cost_usd=252.0)
        d = evaluate(original_summary(), deferral, provenance="real-measured")
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertFalse(d["checks"]["sample_ok"])
        self.assertTrue(any("sample too small" in r for r in d["reasons"]))

    def test_synthetic_only_data_keeps_original_policy(self):
        deferral = arm_summary(human_minutes=250.0, total_cost_usd=252.0, data_provenance="synthetic-frozen-unseen")
        d = evaluate(original_summary(), deferral)
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertFalse(d["checks"]["real_measured"])
        self.assertTrue(any("only synthetic data" in r for r in d["reasons"]))

    def test_unverifiable_counterfactual_keeps_original_policy(self):
        d = evaluate(
            original_summary(), arm_summary(human_minutes=250.0, total_cost_usd=252.0),
            provenance="real-measured", counterfactual_verifiable=False,
        )
        self.assertEqual(d["decision"], "keep_original_policy")
        self.assertTrue(any("counterfactual is not verifiable" in r for r in d["reasons"]))

    def test_committed_decision_matches_recomputation(self):
        committed = json.loads((ROOT / "results/decision.json").read_text(encoding="utf-8"))
        again = measurements.build()
        recomputed = decide.evaluate(PROTOCOL, again["original-policy"], again["deferral-allowed"], again["control"], provenance=again["provenance"])
        self.assertEqual(committed["decision"], recomputed["decision"])
        self.assertEqual(committed["selected_policy"], recomputed["selected_policy"])
        self.assertEqual(committed["decision"], "keep_original_policy")
        self.assertEqual(committed["selected_policy"], "original-policy")

    def test_committed_measurements_are_reproducible(self):
        committed = json.loads((ROOT / "results/measurements.json").read_text(encoding="utf-8"))
        self.assertEqual(committed, measurements.build())

    def test_committed_selection_record_carries_path_and_rollback(self):
        selection = json.loads((ROOT / "results/selection.json").read_text(encoding="utf-8"))
        self.assertEqual(selection["schema"], "harness.rsi016.selection/v1")
        self.assertEqual(selection["selected_policy"], "original-policy")
        self.assertTrue(selection["original_policy"])
        self.assertTrue(selection["adoption_path"])
        self.assertTrue(selection["rollback_conditions"])
        self.assertTrue(selection["rollback_triggers"])
        self.assertEqual(selection["recheck"]["status"], "not_run_keep_original")


class RecheckTest(unittest.TestCase):
    def test_keep_original_policy_is_not_rechecked(self):
        decision = evaluate(original_summary(), arm_summary(human_minutes=400.0, total_cost_usd=420.0))
        record = decide.recheck(PROTOCOL, decision)
        self.assertEqual(record["status"], "not_run_keep_original")
        self.assertFalse(record["adopted"])

    def test_worth_trying_is_confirmed_on_next_batch(self):
        decision = evaluate(original_summary(), arm_summary(human_minutes=250.0, total_cost_usd=252.0), provenance="real-measured")
        self.assertEqual(decision["decision"], "worth_trying_on_next_batch")
        record = decide.recheck(
            PROTOCOL, decision, original_summary(), arm_summary(human_minutes=250.0, total_cost_usd=252.0),
            CONTROL_OK, provenance="real-measured",
        )
        self.assertEqual(record["status"], "confirmed")
        self.assertTrue(record["adopted"])

    def test_missing_next_batch_is_rolled_back(self):
        decision = evaluate(original_summary(), arm_summary(human_minutes=250.0, total_cost_usd=252.0), provenance="real-measured")
        record = decide.recheck(PROTOCOL, decision, None, None, None)
        self.assertEqual(record["status"], "insufficient_evidence")
        self.assertTrue(record["rolled_back"])

    def test_failing_next_batch_is_rolled_back(self):
        decision = evaluate(original_summary(), arm_summary(human_minutes=250.0, total_cost_usd=252.0), provenance="real-measured")
        record = decide.recheck(
            PROTOCOL, decision, original_summary(), arm_summary(human_minutes=400.0, total_cost_usd=420.0),
            CONTROL_OK, provenance="real-measured",
        )
        self.assertEqual(record["status"], "rolled_back")
        self.assertTrue(record["rolled_back"])


class BackfillTest(unittest.TestCase):
    def test_backfill_fields_are_complete(self):
        doc = json.loads((ROOT / "results/feedback-to-86.json").read_text(encoding="utf-8"))
        for key in (
            "schema", "issue", "source_experiment", "source_protocol_sha256", "opportunities",
            "summary", "rule_revision", "original_policy", "human_adoption_path",
            "rollback_conditions", "rollback_triggers",
        ):
            self.assertIn(key, doc)
        self.assertEqual(doc["issue"], 86)
        self.assertEqual(doc["schema"], "harness.rsi016.feedback86/v1")
        for row in doc["opportunities"]:
            for key in ("opportunity_id", "provenance", "predicted_wait", "actual_wait", "difference"):
                self.assertIn(key, row)
        revision = doc["rule_revision"]
        self.assertTrue(revision["rule"])
        self.assertTrue(revision["why"])
        self.assertTrue(revision["falsifiable_by"])

    def test_backfill_unknowns_stay_unknown(self):
        doc = json.loads((ROOT / "results/feedback-to-86.json").read_text(encoding="utf-8"))
        real = [r for r in doc["opportunities"] if r["opportunity_id"] == "Q-1063a97f"]
        self.assertEqual(len(real), 1)
        self.assertTrue(policy.is_unknown(real[0]["predicted_wait"]["cost_usd"]))
        self.assertTrue(policy.is_unknown(real[0]["difference"]["cost_usd"]))

    def test_backfill_matches_recomputation(self):
        committed = json.loads((ROOT / "results/feedback-to-86.json").read_text(encoding="utf-8"))
        self.assertEqual(committed, backfill.build())


class ScenarioAndHistoryTest(unittest.TestCase):
    def test_all_scenarios_pass(self):
        doc = replay.scenarios(PROTOCOL)
        self.assertTrue(doc["all_ok"], doc["scenarios"])
        names = [row["scenario"] for row in doc["scenarios"]]
        self.assertTrue(any("on time" in n for n in names))
        self.assertTrue(any("never arrives" in n for n in names))
        self.assertTrue(any("window moves earlier" in n for n in names))
        self.assertTrue(any("predecessor" in n for n in names))

    def test_real_history_replays_and_keeps_unknowns(self):
        history = replay.real_history(BINARY if Path(BINARY).exists() else None)
        self.assertEqual(history["provenance"], "real-history")
        self.assertEqual(history["rsi009_queue"]["candidates"], 20)
        self.assertEqual(len(history["rsi009_queue"]["unknown_score_ids"]), 4)
        self.assertTrue(history["rsi009_queue"]["unknown_is_not_zero"])
        self.assertTrue(history["rsi013_timing"]["all_match"])
        self.assertEqual(history["rsi014_clock"]["valid_count"], 7)
        self.assertEqual(history["rsi014_clock"]["invalid_count"], 1)
        self.assertEqual(history["rsi010_decision"]["decision"], "keep_original_policy")
        self.assertTrue(history["rsi009_review"]["predicted_cost_unknown"])
        if history["rsi013_timing"]["binary"]:
            self.assertTrue(all(history["rsi013_timing"]["binary"]["matches_expected"]))

    def test_history_replay_does_not_modify_frozen_results(self):
        committed = json.loads((ROOT / "results/history-replay.json").read_text(encoding="utf-8"))
        self.assertEqual(committed["rsi009_queue"]["candidates"], 20)
        self.assertEqual(committed["rsi007_real"]["arms"]["baseline"]["passed"], 2)
        self.assertEqual(committed["rsi007_real"]["arms"]["direct"]["passed"], 1)
        self.assertEqual(committed["rsi011_reverify"]["runs"][0]["verdict"], "accept")
        self.assertEqual(committed["rsi011_reverify"]["runs"][1]["verdict"], "reject")
        self.assertEqual(committed["rsi005_rounds"]["rounds"][0]["human_steps"], 5)

    def test_calibration_cases_produce_expected_decisions(self):
        calibration = json.loads((ROOT / "calibration/calibration.json").read_text(encoding="utf-8"))
        for case in calibration["cases"]:
            now = case.get("now") or "2026-12-22T12:00:00Z"
            decision, _, _ = policy.timing_decide(case, now)
            self.assertEqual(decision, case["expected_decision"], f"{case['id']}: {decision}")

    def test_committed_scenarios_and_counterexamples_match_recomputation(self):
        committed_s = json.loads((ROOT / "results/scenarios.json").read_text(encoding="utf-8"))
        committed_c = json.loads((ROOT / "results/counterexamples.json").read_text(encoding="utf-8"))
        self.assertEqual(committed_s, replay.scenarios(PROTOCOL))
        self.assertEqual(committed_c, replay.counterexamples(PROTOCOL))


class DisclosureTest(unittest.TestCase):
    def test_future_answers_do_not_change_earlier_decisions(self):
        """No lookahead: changing an answer that arrives later cannot change a decision made before it."""
        base = policy.simulate_arm("deferral-allowed", CANDIDATES, ANSWERS, PROTOCOL, arm_id="deferral-allowed")
        changed = copy.deepcopy(ANSWERS)
        # Move H-06's upstream release to a much later time (after its latest start) and change its
        # triggered outcome; H-06 is deferred at 2026-12-22T00:00:00Z, so earlier decisions must stay.
        changed["candidates"]["H-06"]["events"] = [
            {"at": "2026-12-24T23:59:00Z", "kind": "upstream_release", "trigger_met": True, "detail": "late release"}
        ]
        changed["candidates"]["H-06"]["triggered"] = {
            "tokens": 1000, "cost_usd": 0.01, "human_minutes": 1, "rework_minutes": 0,
            "maintenance_minutes": 0, "failures": 0, "quality_passed": 3, "quality_total": 3,
            "authorization_preserved": True,
        }
        after = policy.simulate_arm("deferral-allowed", CANDIDATES, changed, PROTOCOL, arm_id="deferral-allowed")
        cutoff = "2026-12-24T23:00:00Z"
        before_rows = {r["candidate_id"]: r for r in base["per_candidate"] if r["candidate_id"] != "H-06"}
        after_rows = {r["candidate_id"]: r for r in after["per_candidate"] if r["candidate_id"] != "H-06"}
        # Every other candidate's decision is unchanged by H-06's later answer, except candidates that
        # share the worker queue after H-06's start time; compare the decisions before the cutoff.
        for cid, row in before_rows.items():
            if row["started_at"] and row["started_at"] < cutoff:
                self.assertEqual(row["decision"], after_rows[cid]["decision"], cid)
                self.assertEqual(row["started_at"], after_rows[cid]["started_at"], cid)
        before_events = [t for t in base["timeline"] if t["at"] < cutoff]
        after_events = [t for t in after["timeline"] if t["at"] < cutoff]
        self.assertEqual(before_events, after_events)

    def test_original_policy_decision_at_start_ignores_future_answers(self):
        base = policy.simulate_arm("original-policy", CANDIDATES, ANSWERS, PROTOCOL, arm_id="original-policy")
        changed = copy.deepcopy(ANSWERS)
        changed["candidates"]["H-08"]["start"]["human_minutes"] = 9999
        after = policy.simulate_arm("original-policy", CANDIDATES, changed, PROTOCOL, arm_id="original-policy")
        self.assertEqual(base["per_candidate"][0], after["per_candidate"][0])
        self.assertEqual(base["per_candidate"][0]["started_at"], "2026-12-22T00:00:00Z")

    def test_release_dates_and_customer_results_are_not_in_candidate_records(self):
        for cand in CANDIDATES["candidates"]:
            self.assertNotIn("release_at", cand)
            self.assertNotIn("customer_result", cand)
            self.assertNotIn("triggered", cand)
        for cid, ans in ANSWERS["candidates"].items():
            self.assertNotIn("release_at", ans)
            self.assertNotIn("customer_result", ans)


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
            print(f"ok - {case.id().split('.')[-1]}")
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print(f"not ok - {case.id().split('.')[-1]}\n{trace}")
    print(f"rsi016 tests: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
