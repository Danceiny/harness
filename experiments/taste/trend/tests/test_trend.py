#!/usr/bin/env python3
"""Tests for Taste RSI T07 (#147): evidence- and freshness-bound trend judgments.

Offline only: reads locked snapshots on disk, never touches the network, a model, the wall clock
or the real ~/.harness. Standard library only; Python 3.9 compatible.

Run: python3 -B experiments/taste/trend/tests/test_trend.py
Prints `ok - <name>` lines and a final `taste trend tests: N/N passed` summary.
"""
from __future__ import annotations

import ast
import copy
import json
import os
import shutil
import socket
import sys
import tempfile
import unittest
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
TREND = os.path.dirname(HERE)
TASTE = os.path.dirname(TREND)
sys.path.insert(0, TREND)
sys.path.insert(0, TASTE)

import replay  # noqa: E402
import table  # noqa: E402
import trend_protocol as tp  # noqa: E402

SAMPLES = os.path.join(TREND, "samples")
T02 = os.path.join(TASTE, "snapshots", "2026-12-23")
T05 = os.path.join(TASTE, "fatigue", "snapshots", "2026-12-23")
NOW = "2026-12-24T12:00:00Z"


def load_sample(name):
    return json.load(open(os.path.join(SAMPLES, name + ".json"), encoding="utf-8"))


def pt(year, value, collected="2026-12-23T20:53:00Z", rid=None):
    return {
        "year": year, "value": value,
        "window": {"start": "%d-11-01T00:00:00Z" % year, "end": "%d-11-30T23:59:59Z" % year},
        "collected_at": collected,
        "record_id": rid or ("R-%d" % year),
        "snapshot_path": "experiments/taste/trend/samples/synthetic",
        "record_path": "records/%d.json" % year,
    }


def series_signal(metric, dimension, kind, values, collected="2026-12-23T20:53:00Z", unit="percent",
                  source="synthetic-source", sid=None, years=None):
    years = years or [p[0] for p in values]
    return {
        "id": sid or ("sig-" + metric), "metric": metric, "dimension": dimension, "evidence_kind": kind,
        "source": source, "source_version": "v-synthetic", "unit": unit,
        "collected_at": collected,
        "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-11-30T23:59:59Z", "years": years},
        "region": "global",
        "series": [pt(y, v, collected, rid="%s-%d" % (metric, y)) for y, v in values],
        "coverage": {"days_present": 30 * len(values), "days_expected": 30 * len(values)},
        "uncertainty": {"level": "low", "reason": "synthetic series"},
        "counter_evidence": [], "evidence_refs": ["%s-%d" % (metric, y) for y, _ in values],
        "snapshot_path": "experiments/taste/trend/samples/synthetic",
    }


def scalar_signal(dimension, kind, value, metric=None, calibrated=None, generalizable=True,
                  collected="2026-12-23T20:53:00Z", unit="ratio", sid=None):
    return {
        "id": sid or ("scalar-" + dimension), "metric": metric or (dimension + "_measure"),
        "dimension": dimension, "evidence_kind": kind,
        "source": "synthetic-" + dimension, "source_version": "v-synthetic", "unit": unit,
        "collected_at": collected,
        "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-11-30T23:59:59Z", "years": [2024, 2025, 2026]},
        "region": "global", "value": value,
        "coverage": {"days_present": 30, "days_expected": 30},
        "uncertainty": {"level": "low", "reason": "synthetic scalar"},
        "counter_evidence": [], "evidence_refs": ["S-" + (sid or dimension)],
        "snapshot_path": "experiments/taste/trend/samples/synthetic",
        "calibrated": calibrated, "generalizable_to_key": generalizable,
    }


def key(style="glassmorphism", audience="public_web", region="global", window="2024-2026"):
    return {"style": style, "audience": audience, "region": region, "window": window}


class TrendTests(unittest.TestCase):

    # --- glassmorphism replay from the locked snapshots --------------------------------------

    def test_glassmorphism_replay_is_technical_expansion_with_public_fatigue_unknown(self):
        report = replay.replay_glassmorphism(T02, T05, NOW)
        problems = replay.assert_glassmorphism(report)
        self.assertEqual(problems, [], problems)
        j = report["judgment"]
        self.assertEqual(j["schema"], "harness.taste.trend/v1")
        self.assertEqual(j["popularity_stage"]["value"], "growing")
        self.assertEqual(j["popularity_stage"]["detail"]["code"], "technical_expansion")
        self.assertEqual(j["popularity_stage"]["detail"]["zh"], "技术扩张")
        self.assertEqual(j["fatigue_risk"]["value"], "unknown")
        self.assertEqual(j["fatigue_risk"]["label_zh"], "公众疲劳未知")
        self.assertFalse(j["fatigue_risk"]["calibrated_verdict"])
        self.assertEqual(j["growth_call"]["value"], "meaningful_growth")
        dims = j["dimensions"]
        for d in ("stock", "new", "momentum"):
            self.assertEqual(dims[d]["status"], "rising", d)
        for d in ("demand", "recognition", "exposure", "differentiation", "fatigue", "templating"):
            self.assertEqual(dims[d]["status"], "unknown", d)
            self.assertTrue(tp.is_unknown(dims[d]["value"]), d)

    def test_glassmorphism_replay_uses_the_locked_t02_baseline_and_deltas(self):
        report = replay.replay_glassmorphism(T02, T05, NOW)
        base = report["baseline"]
        self.assertEqual(base["chrome_baseline"], {"2024": 22.23, "2025": 28.61, "2026": 38.48})
        self.assertEqual(base["github_baseline"], {"2024": 371, "2025": 2010, "2026": 4709})
        self.assertEqual(base["chrome_deltas"]["2024->2025"]["relative_change_pct_1dp"], 28.7)
        self.assertEqual(base["chrome_deltas"]["2025->2026"]["relative_change_pct_1dp"], 34.5)
        self.assertEqual(base["github_deltas"]["2024->2025"]["relative_change_pct_1dp"], 441.8)
        self.assertEqual(base["github_deltas"]["2025->2026"]["relative_change_pct_1dp"], 134.3)
        # values come from the T02 records on disk, not from hard-coded numbers
        t02 = replay.load_t02(T02)
        chrome_values = sorted(r["value"] for r in t02["observations"].values() if r["unit"] == "share_of_page_loads")
        self.assertEqual(chrome_values, [22.2311205, 28.6105215, 38.476767])
        github_values = sorted(r["value"] for r in t02["observations"].values() if r["unit"] == "repo_count")
        self.assertEqual(github_values, [371, 2010, 4709])

    def test_glassmorphism_replay_never_reads_non_exhaustive_hn_counts_as_growth(self):
        report = replay.replay_glassmorphism(T02, T05, NOW)
        j = report["judgment"]
        # HN per-year counts are recorded in detail only; no cell uses them as a growth series
        self.assertNotIn("new", [fig["id"] for fig in j["context_signals"]])
        for d in tp.DIMENSIONS:
            cell = j["dimensions"][d]
            for r in cell.get("records") or []:
                self.assertNotIn("O-taste-hn-", str(r.get("record_id")), d)
        self.assertIn("non-exhaustive", json.dumps(j["dimensions"]["fatigue"]["counter_evidence"]))
        self.assertIn("exhaustiveNbHits=false", json.dumps(j["fatigue_risk"]["reason"]) + json.dumps(j["dimensions"]["fatigue"]))

    def test_glassmorphism_replay_without_t05_still_fatigue_unknown(self):
        report = replay.replay_glassmorphism(T02, None, NOW)
        self.assertEqual(report["judgment"]["fatigue_risk"]["value"], "unknown")
        self.assertEqual(report["judgment"]["popularity_stage"]["value"], "growing")
        self.assertEqual(replay.assert_glassmorphism(report), [])

    def test_liquid_glass_is_separate_and_never_merged(self):
        lg = replay.replay_liquid_glass(T02, NOW)
        self.assertEqual(lg["key"]["style"], "liquid-glass")
        self.assertEqual(lg["summary"]["popularity_stage"], "unknown")
        self.assertEqual(lg["summary"]["fatigue_risk"], "unknown")
        self.assertEqual(lg["judgment"]["dimensions"]["stock"]["value"]["unknown"].count("source_missing"), 1)
        self.assertEqual(lg["judgment"]["dimensions"]["stock"]["records"], [])
        # a glassmorphism judgment never contains liquid-glass records
        g = replay.replay_glassmorphism(T02, T05, NOW)
        self.assertNotIn("liquid", json.dumps(g["judgment"]["dimensions"], ensure_ascii=False).lower())

    def test_glassmorphism_replay_cli_prints_assertable_last_line(self):
        import subprocess
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "replay.py"), "--glassmorphism"],
                              capture_output=True, text=True, cwd=os.path.dirname(os.path.dirname(os.path.dirname(TASTE))))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        last = [l for l in proc.stdout.splitlines() if l.strip()][-1]
        self.assertTrue(last.startswith("taste-trend-ok "), last)
        self.assertIn("cases=1", last)
        self.assertIn("glassmorphism_stage=growing", last)
        self.assertIn("fatigue=unknown", last)

    # --- two separate outputs ----------------------------------------------------------------

    def test_mainstream_and_elevated_fatigue_coexist_as_two_independent_outputs(self):
        signals = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 40.0), (2025, 41.0), (2026, 41.5)]),
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 4000), (2025, 4000), (2026, 4000)], unit="count"),
            scalar_signal("recognition", "recognition", 0.85, calibrated=True),
            scalar_signal("fatigue", "fatigue", 0.65, calibrated=True, generalizable=True),
            scalar_signal("templating", "templating", 0.70, calibrated=True),
            scalar_signal("differentiation", "differentiation", 0.20, calibrated=True),
        ]
        j = table.assess(key("coexist-style"), signals, NOW)
        self.assertEqual(j["popularity_stage"]["value"], "mainstream")
        self.assertEqual(j["fatigue_risk"]["value"], "elevated")
        self.assertTrue(j["fatigue_risk"]["calibrated_verdict"])
        # stage inputs exclude fatigue/templating/differentiation
        for d in j["popularity_stage"]["inputs"]:
            self.assertIn(d, ("stock", "new", "momentum", "recognition"))
        for d in j["fatigue_risk"]["inputs"]:
            self.assertIn(d, ("fatigue", "templating", "differentiation"))
        # the same signals with found non-fatigue produce the same stage
        signals2 = copy.deepcopy(signals)
        for s in signals2:
            if s["dimension"] == "fatigue":
                s["value"] = 0.05
        j2 = table.assess(key("coexist-style"), signals2, NOW)
        self.assertEqual(j2["popularity_stage"]["value"], "mainstream")
        self.assertEqual(j2["fatigue_risk"]["value"], "none_observed")

    def test_uncalibrated_leads_never_give_elevated_or_a_calibrated_verdict(self):
        signals = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 45.0), (2025, 50.0), (2026, 50.5)]),
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 1000), (2025, 1000), (2026, 1000)], unit="count"),
            scalar_signal("fatigue", "fatigue", 0.99, calibrated=False, generalizable=True),
            scalar_signal("templating", "templating", 0.90, calibrated=True),
            scalar_signal("differentiation", "differentiation", 0.05, calibrated=True),
        ]
        j = table.assess(key("leads-style"), signals, NOW)
        self.assertEqual(j["fatigue_risk"]["value"], "leads_only")
        self.assertFalse(j["fatigue_risk"]["calibrated_verdict"])
        self.assertEqual(j["fatigue_risk"]["rule"], "R-FATIGUE-LEADS-ONLY")
        self.assertEqual(j["popularity_stage"]["value"], "mainstream")

    def test_templating_and_differentiation_alone_never_produce_a_fatigue_verdict(self):
        signals = [
            scalar_signal("templating", "templating", 0.95, calibrated=True),
            scalar_signal("differentiation", "differentiation", 0.02, calibrated=True),
        ]
        j = table.assess(key("no-fatigue-measure"), signals, NOW)
        self.assertEqual(j["fatigue_risk"]["value"], "unknown")
        self.assertEqual(j["fatigue_risk"]["rule"], "R-FATIGUE-UNKNOWN-MISSING")
        self.assertEqual(j["dimensions"]["templating"]["status"], "flat")
        self.assertEqual(j["dimensions"]["differentiation"]["status"], "flat")

    # --- synthetic counterexamples ------------------------------------------------------------

    def test_counterexample_high_frequency_classic(self):
        doc = load_sample("high_frequency_classic")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        exp = doc["expected"]
        self.assertEqual(j["popularity_stage"]["value"], "mainstream")
        self.assertEqual(j["popularity_stage"]["detail"]["code"], "classic")
        self.assertEqual(j["popularity_stage"]["rule"], "R-STAGE-MAINSTREAM-CLASSIC")
        self.assertEqual(j["fatigue_risk"]["value"], "none_observed")
        self.assertEqual(j["dimensions"]["stock"]["status"], "flat")
        self.assertEqual(j["dimensions"]["new"]["status"], "flat")
        self.assertEqual(j["dimensions"]["momentum"]["status"], "flat")
        self.assertEqual(j["dimensions"]["recognition"]["status"], "flat")
        self.assertEqual(j["dimensions"]["recognition"]["level"], "high")
        self.assertEqual(j["dimensions"]["recognition"]["value"], 0.82)
        for d, want in exp["cells"].items():
            self.assertEqual(j["dimensions"][d]["status"], want, d)

    def test_counterexample_over_adoption_allows_high_prevalence_and_fatigue_together(self):
        doc = load_sample("over_adoption")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(j["popularity_stage"]["value"], "mainstream")
        self.assertEqual(j["fatigue_risk"]["value"], "leads_only")
        self.assertEqual(j["dimensions"]["templating"]["level"], "high")
        self.assertEqual(j["dimensions"]["differentiation"]["level"], "low")
        self.assertEqual(j["dimensions"]["fatigue"]["details"]["calibrated"], False)
        # the coexistence is recorded, not collapsed to one label
        self.assertNotEqual(j["popularity_stage"]["value"], j["fatigue_risk"]["value"])

    def test_counterexample_revival_is_not_decline(self):
        doc = load_sample("revival")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(j["popularity_stage"]["value"], "reviving")
        self.assertEqual(j["popularity_stage"]["detail"]["code"], "revival")
        self.assertEqual(j["popularity_stage"]["rule"], "R-STAGE-REVIVING")
        self.assertNotEqual(j["popularity_stage"]["value"], "declining")
        self.assertEqual(j["fatigue_risk"]["value"], "none_observed")
        self.assertEqual(j["dimensions"]["stock"]["status"], "rising")
        # the trough is visible in the value/detail
        self.assertIn(-33.333333, [round(s, 6) for s in j["dimensions"]["stock"]["details"]["steps_pct"]])
        self.assertIn(29.166667, [round(s, 6) for s in j["dimensions"]["stock"]["details"]["steps_pct"]])

    def test_counterexample_source_conflict_blocks_meaningful_growth(self):
        doc = load_sample("source_conflict")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(j["growth_call"]["value"], "reported_not_trend")
        self.assertEqual(j["growth_call"]["rule"], "R-MMI-DISAGREE")
        self.assertEqual(j["popularity_stage"]["value"], "unknown")
        self.assertEqual(j["popularity_stage"]["detail"]["code"], "sources_conflict")
        self.assertEqual(j["popularity_stage"]["uncertainty"], "high")
        self.assertEqual(j["dimensions"]["momentum"]["status"], "unknown")
        self.assertEqual(j["dimensions"]["momentum"]["uncertainty"]["level"], "high")
        self.assertEqual(j["dimensions"]["momentum"]["uncertainty"]["reason"].count("sources_conflict"), 1)
        self.assertIn("source conflict", " ".join(j["dimensions"]["momentum"]["counter_evidence"]))
        self.assertIn("disagreeing source", " ".join(j["growth_call"]["counter_evidence"]))

    def test_counterexample_stale_is_not_a_current_verdict(self):
        doc = load_sample("stale")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(j["dimensions"]["stock"]["status"], "stale")
        self.assertEqual(j["dimensions"]["new"]["status"], "stale")
        self.assertTrue(j["dimensions"]["stock"]["freshness"]["stale"])
        self.assertTrue(j["dimensions"]["new"]["freshness"]["stale"])
        self.assertGreater(j["dimensions"]["stock"]["freshness"]["age_seconds"], 604800)
        self.assertIn("stale", j["dimensions"]["stock"]["value"]["unknown"])
        self.assertEqual(j["dimensions"]["momentum"]["status"], "unknown")
        self.assertIn("stale", j["dimensions"]["momentum"]["value"]["unknown"])
        self.assertEqual(j["popularity_stage"]["value"], "unknown")
        self.assertEqual(j["fatigue_risk"]["value"], "unknown")
        self.assertEqual(j["growth_call"]["value"], "unknown")
        self.assertEqual(j["growth_call"]["rule"], "R-MMI-MISSING")
        self.assertIn("stale", json.dumps(j["growth_call"]["counter_evidence"]))

    def test_counterexample_single_source_is_reported_not_trend(self):
        doc = load_sample("single_source")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(j["growth_call"]["value"], "reported_not_trend")
        self.assertEqual(j["growth_call"]["rule"], "R-MMI-SINGLE-SOURCE")
        self.assertIn("single source", j["growth_call"]["reason"])
        self.assertEqual(j["dimensions"]["stock"]["status"], "rising")
        self.assertEqual(j["dimensions"]["new"]["status"], "unknown")

    def test_counterexample_missing_demand_not_filled_by_supply(self):
        doc = load_sample("missing_demand")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        demand = j["dimensions"]["demand"]
        self.assertEqual(demand["status"], "unknown")
        self.assertTrue(tp.is_unknown(demand["value"]))
        self.assertIn("source_missing", demand["value"]["unknown"])
        self.assertIn("supply is not demand", " ".join(demand["counter_evidence"]))
        self.assertEqual(demand["records"], [])
        self.assertEqual(demand["evidence_refs"], [])
        # supply signals did populate new/templating, but never demand
        self.assertEqual(j["dimensions"]["new"]["status"], "flat")
        self.assertEqual(j["dimensions"]["templating"]["status"], "flat")

    def test_counterexample_empty_sample_is_unknown_never_zero(self):
        doc = load_sample("empty_sample")
        j = table.assess(doc["key"], [], doc["now"])
        self.assertEqual(j["popularity_stage"]["value"], "unknown")
        self.assertEqual(j["fatigue_risk"]["value"], "unknown")
        self.assertEqual(j["growth_call"]["value"], "unknown")
        for d in tp.DIMENSIONS:
            self.assertEqual(j["dimensions"][d]["status"], "unknown", d)
            self.assertTrue(tp.is_unknown(j["dimensions"][d]["value"]), d)
            self.assertNotEqual(j["dimensions"][d]["value"], 0)

    def test_counterexample_lookahead_is_refused_with_named_error(self):
        doc = load_sample("lookahead")
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(doc["key"], doc["signals"], doc["now"])
        self.assertEqual(caught.exception.code, "lookahead_refused")
        self.assertIn("collected_at", caught.exception.message)

    # --- lookahead variants -------------------------------------------------------------------

    def test_lookahead_refused_for_event_at_window_end_and_series_point(self):
        base = {
            "id": "s", "metric": "css_share_november_median", "dimension": "stock", "evidence_kind": "usage",
            "source": "x", "source_version": "v", "unit": "percent", "collected_at": "2026-12-23T00:00:00Z",
            "window": {"start": "2024-11-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"},
            "value": 30.0, "coverage": {"days_present": 30, "days_expected": 30},
            "uncertainty": {"level": "low", "reason": "x"}, "counter_evidence": [], "evidence_refs": ["r"],
        }
        # event_at after now
        s = copy.deepcopy(base); s["event_at"] = "2026-12-25T00:00:00Z"
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [s], NOW)
        self.assertEqual(caught.exception.code, "lookahead_refused")
        # window end after now
        s = copy.deepcopy(base); s["window"] = {"start": "2024-11-01T00:00:00Z", "end": "2026-12-25T00:00:00Z"}
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [s], NOW)
        self.assertEqual(caught.exception.code, "lookahead_refused")
        # a series point collected after now
        s = copy.deepcopy(base)
        s["collected_at"] = "2026-12-23T00:00:00Z"
        s["window"] = {"start": "2024-11-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"}
        s.pop("value")
        s["series"] = [
            {"year": 2025, "value": 28.0, "window": {"start": "2025-11-01T00:00:00Z", "end": "2025-11-30T23:59:59Z"}, "collected_at": "2026-12-23T00:00:00Z"},
            {"year": 2026, "value": 38.0, "window": {"start": "2026-11-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"}, "collected_at": "2026-12-25T00:00:00Z"},
        ]
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [s], NOW)
        self.assertEqual(caught.exception.code, "lookahead_refused")
        # second-resolution boundary: exactly at now is allowed
        s = copy.deepcopy(base); s["collected_at"] = NOW
        s["window"] = {"start": "2024-11-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"}
        j = table.assess(key(), [s], NOW)
        self.assertEqual(j["dimensions"]["stock"]["status"], "flat")

    def test_event_at_after_collected_at_is_invalid(self):
        s = series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 25.0), (2026, 30.0)])
        s["event_at"] = "2026-12-24T00:00:00Z"  # after collected_at 2026-12-23T20:53:00Z
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [s], NOW)
        self.assertEqual(caught.exception.code, "invalid_signal")

    # --- MMI rule -----------------------------------------------------------------------------

    def test_mmi_both_sources_same_direction_and_each_at_least_10_percent(self):
        both = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 22.0), (2026, 23.0)]),  # +15%
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 100), (2025, 120), (2026, 130)], unit="count"),  # +30%
        ]
        j = table.assess(key(), both, NOW)
        self.assertEqual(j["growth_call"]["value"], "meaningful_growth")
        self.assertEqual(j["growth_call"]["rule"], "R-MMI-DUAL-SOURCE")
        self.assertEqual(j["growth_call"]["sources"]["css_share_november_median"]["relative_change_pct"], 15.0)
        self.assertEqual(j["growth_call"]["sources"]["github_new_repo_count_jul_nov"]["relative_change_pct"], 30.0)

    def test_mmi_below_10_percent_on_one_source_is_reported_not_trend(self):
        one_small = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 21.0), (2026, 21.8)]),  # +9%
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 100), (2025, 130), (2026, 160)], unit="count"),  # +60%
        ]
        j = table.assess(key(), one_small, NOW)
        self.assertEqual(j["growth_call"]["value"], "reported_not_trend")
        self.assertIn("below_threshold", " ".join(j["growth_call"]["counter_evidence"]))
        self.assertIn("css_share_november_median", " ".join(j["growth_call"]["counter_evidence"]))

    def test_mmi_exactly_10_percent_counts_as_meaningful(self):
        exact = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 21.0), (2026, 22.0)]),  # +10.0%
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 100), (2025, 110), (2026, 110)], unit="count"),  # +10.0%
        ]
        j = table.assess(key(), exact, NOW)
        self.assertEqual(j["growth_call"]["sources"]["css_share_november_median"]["relative_change_pct"], 10.0)
        self.assertEqual(j["growth_call"]["sources"]["github_new_repo_count_jul_nov"]["relative_change_pct"], 10.0)
        self.assertEqual(j["growth_call"]["value"], "meaningful_growth")

    def test_mmi_both_falling_is_reported_not_trend(self):
        down = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 40.0), (2025, 32.0), (2026, 28.0)]),
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 4000), (2025, 3000), (2026, 2000)], unit="count"),
        ]
        j = table.assess(key(), down, NOW)
        self.assertEqual(j["growth_call"]["value"], "reported_not_trend")
        self.assertEqual(j["growth_call"]["rule"], "R-MMI-FALLING-BOTH")
        self.assertEqual(j["popularity_stage"]["value"], "declining")

    def test_mmi_declared_window_restricts_points(self):
        # 2026 is outside the declared window 2024-2025 and must not influence the call
        signals = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 25.0), (2026, 1.0)]),
            series_signal("github_new_repo_count_jul_nov", "new", "supply", [(2024, 100), (2025, 120), (2026, 1)], unit="count"),
        ]
        j = table.assess(key(window="2024-2025"), signals, NOW)
        self.assertEqual(j["growth_call"]["value"], "meaningful_growth")
        self.assertEqual(j["dimensions"]["stock"]["value"]["latest"], 25.0)
        self.assertEqual(j["dimensions"]["stock"]["status"], "rising")

    # --- missing input, never inferred across dimensions --------------------------------------

    def test_missing_dimension_is_unknown_with_reason_never_zero(self):
        doc = load_sample("empty_sample")
        j = table.assess(doc["key"], doc["signals"], doc["now"])
        reasons = {
            "stock": "T02", "new": "T04", "momentum": "T02", "demand": "T04/T06/T08",
            "recognition": "T09", "exposure": "T08", "fatigue": "T05", "templating": "T04", "differentiation": "T06",
        }
        for d, src in reasons.items():
            cell = j["dimensions"][d]
            self.assertIn("source_missing: " + src, cell["value"]["unknown"], d)

    def test_adding_t04_supply_does_not_populate_demand(self):
        doc = load_sample("missing_demand")
        j1 = table.assess(doc["key"], doc["signals"], doc["now"])
        t04 = {
            "id": "t04-producthunt", "metric": "product_hunt_launches", "dimension": "new", "evidence_kind": "supply",
            "source": "product-hunt-atom", "source_version": "v-synthetic", "unit": "count",
            "collected_at": "2026-12-23T20:53:00Z",
            "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-11-30T23:59:59Z", "years": [2024, 2025, 2026]},
            "region": "global", "value": 130, "coverage": {"days_present": 30, "days_expected": 30},
            "uncertainty": {"level": "medium", "reason": "supply only"}, "counter_evidence": [],
            "evidence_refs": ["S-t04-ph"], "snapshot_path": "experiments/taste/trend/samples/synthetic",
        }
        j2 = table.assess(doc["key"], doc["signals"] + [t04], doc["now"])
        self.assertEqual(j2["dimensions"]["demand"]["status"], "unknown")
        self.assertTrue(tp.is_unknown(j2["dimensions"]["demand"]["value"]))
        self.assertEqual(j1["dimensions"]["demand"]["value"], j2["dimensions"]["demand"]["value"])
        self.assertIn("product_hunt_launches", " ".join(j2["dimensions"]["demand"]["counter_evidence"]))

    def test_supply_signal_cannot_be_placed_in_demand_dimension(self):
        s = series_signal("npm_package_count", "demand", "supply", [(2024, 10), (2025, 20), (2026, 30)], unit="count")
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [s], NOW)
        self.assertEqual(caught.exception.code, "evidence_kind_not_allowed")
        self.assertIn("demand", caught.exception.message)

    def test_usage_does_not_fill_recognition_and_popularity_does_not_fill_exposure(self):
        signals = [
            series_signal("css_share_november_median", "stock", "usage", [(2024, 30.0), (2025, 31.0), (2026, 31.5)]),
            {"id": "exp-as-usage", "metric": "css_exposure_attempt", "dimension": "exposure", "evidence_kind": "usage",
             "source": "x", "source_version": "v", "unit": "percent", "collected_at": "2026-12-23T20:53:00Z",
             "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"},
             "value": 30.0, "coverage": {"days_present": 30, "days_expected": 30},
             "uncertainty": {"level": "low", "reason": "x"}, "counter_evidence": [], "evidence_refs": ["r"]},
            {"id": "rec-as-usage", "metric": "usage_as_recognition", "dimension": "recognition", "evidence_kind": "usage",
             "source": "x", "source_version": "v", "unit": "percent", "collected_at": "2026-12-23T20:53:00Z",
             "window": {"start": "2024-01-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"},
             "value": 30.0, "coverage": {"days_present": 30, "days_expected": 30},
             "uncertainty": {"level": "low", "reason": "x"}, "counter_evidence": [], "evidence_refs": ["r"]},
        ]
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), signals[:2], NOW)
        self.assertEqual(caught.exception.code, "evidence_kind_not_allowed")
        with self.assertRaises(tp.TrendError) as caught:
            table.assess(key(), [signals[0], signals[2]], NOW)
        self.assertEqual(caught.exception.code, "evidence_kind_not_allowed")
        j = table.assess(key(), [signals[0]], NOW)
        self.assertEqual(j["dimensions"]["recognition"]["status"], "unknown")
        self.assertEqual(j["dimensions"]["exposure"]["status"], "unknown")

    def test_unknown_value_is_not_zero_and_coverage_insufficient_is_flagged(self):
        s = series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 28.0), (2026, 38.0)])
        s["series"][2]["value"] = {"unknown": "missing_days: 27/30"}
        j = table.assess(key(), [s], NOW)
        self.assertEqual(j["dimensions"]["stock"]["status"], "insufficient")
        self.assertIn("unknown", json.dumps(j["dimensions"]["stock"]["value"]))
        self.assertIn("unknown_points", " ".join(j["dimensions"]["stock"]["counter_evidence"]))
        # coverage shortfall
        s2 = series_signal("css_share_november_median", "stock", "usage", [(2024, 20.0), (2025, 28.0), (2026, 38.0)])
        s2["series"][1]["coverage"] = {"days_present": 27, "days_expected": 30}
        j2 = table.assess(key(), [s2], NOW)
        self.assertEqual(j2["dimensions"]["stock"]["status"], "insufficient")
        self.assertIn("insufficient_coverage", j2["dimensions"]["stock"]["value"]["unknown"])
        self.assertEqual(j2["popularity_stage"]["value"], "unknown")

    def test_extension_hook_signals_populate_only_their_own_dimensions(self):
        t08 = scalar_signal("exposure", "exposure", 0.42, metric="shown_impressions_share")
        t06 = scalar_signal("differentiation", "render", 0.80, metric="render_pairwise_distance")
        t09 = scalar_signal("recognition", "recognition", 0.80, metric="independent_judge_recognition", calibrated=True)
        j = table.assess(key(), [t08, t06, t09], NOW)
        self.assertEqual(j["dimensions"]["exposure"]["status"], "flat")
        self.assertEqual(j["dimensions"]["exposure"]["value"], 0.42)
        self.assertEqual(j["dimensions"]["differentiation"]["status"], "flat")
        self.assertEqual(j["dimensions"]["differentiation"]["level"], "high")
        self.assertEqual(j["dimensions"]["recognition"]["status"], "flat")
        self.assertEqual(j["dimensions"]["recognition"]["level"], "high")
        # none of them populates demand, stock, new, fatigue, templating
        for d in ("demand", "stock", "new", "momentum", "fatigue", "templating"):
            self.assertEqual(j["dimensions"][d]["status"], "unknown", d)

    def test_region_or_audience_mismatch_excludes_signal_with_reason(self):
        s = scalar_signal("exposure", "exposure", 0.9)
        s["audience"] = "hackernews"
        j = table.assess(key(audience="public_web"), [s], NOW)
        self.assertEqual(j["dimensions"]["exposure"]["status"], "unknown")
        self.assertEqual(j["dimensions"]["exposure"]["excluded_signals"][0]["reason"], "audience_mismatch: hackernews != public_web")

    # --- traceability -------------------------------------------------------------------------

    def test_trace_chain_key_to_cell_to_source_to_record_to_raw_window_for_every_cell(self):
        report = replay.replay_glassmorphism(T02, T05, NOW)
        chain = table.trace(report["judgment"])
        self.assertEqual(chain["schema"], "harness.taste.trend.trace/v1")
        self.assertEqual(chain["key"]["style"], "glassmorphism")
        self.assertEqual(len(chain["cells"]), 9)
        self.assertEqual([c["dimension"] for c in chain["cells"]], list(tp.DIMENSIONS))
        for cell in chain["cells"]:
            self.assertIn("status", cell)
            self.assertTrue(cell["window"], cell["dimension"])
            if cell["status"] == "unknown":
                self.assertTrue(cell["unknown"])
                # unknown cells still name the raw window of the key
                self.assertEqual(cell["window"].get("years"), [2024, 2025, 2026])
            else:
                self.assertTrue(cell["records"], cell["dimension"])
                for r in cell["records"]:
                    self.assertTrue(r["record_id"], cell["dimension"])
                    self.assertTrue(r["snapshot_path"], cell["dimension"])
                    self.assertTrue(r["raw_window"], cell["dimension"])
                    self.assertTrue(r["source"], cell["dimension"])
                    self.assertTrue(r["source_version"], cell["dimension"])
                    self.assertTrue(r["collected_at"], cell["dimension"])
        # stock cell traces to the three T02 Chrome observation records and their raw November windows
        stock = [c for c in chain["cells"] if c["dimension"] == "stock"][0]
        ids = [r["record_id"] for r in stock["records"]]
        self.assertEqual(ids, ["O-taste-chrome-backdrop-filter-2024-nov", "O-taste-chrome-backdrop-filter-2025-nov", "O-taste-chrome-backdrop-filter-2026-nov"])
        for r in stock["records"]:
            year = r["record_id"].split("-")[-2]
            self.assertEqual(r["raw_window"]["start"], "%s-11-01T00:00:00Z" % year)
            self.assertEqual(r["raw_window"]["end"], "%s-11-30T23:59:59Z" % year)
            self.assertEqual(r["snapshot_path"], "experiments/taste/snapshots/2026-12-23")
            self.assertEqual(r["source"], "chrome-status-timeline-508")
        # new cell traces to the three T02 GitHub observation records and their Jul-Nov windows
        new = [c for c in chain["cells"] if c["dimension"] == "new"][0]
        self.assertEqual([r["record_id"] for r in new["records"]], [
            "O-taste-github-glassmorphism-2024-julnov", "O-taste-github-glassmorphism-2025-julnov",
            "O-taste-github-glassmorphism-2026-julnov"])
        for r in new["records"]:
            year = r["record_id"].split("-")[-2]
            self.assertEqual(r["raw_window"]["start"], "%s-07-01T00:00:00Z" % year)
            self.assertEqual(r["raw_window"]["end"], "%s-11-30T23:59:59Z" % year)
        # fatigue cell carries the T05 HN record refs but no used records (leads only)
        fatigue = [c for c in chain["cells"] if c["dimension"] == "fatigue"][0]
        self.assertTrue(fatigue["unknown"])
        self.assertEqual(len(fatigue["evidence_refs"]), 3)
        self.assertTrue(all(r.startswith("O-taste-hn-") for r in fatigue["evidence_refs"]))
        # every stock record id exists in the T02 snapshot on disk
        t02 = replay.load_t02(T02)
        for r in stock["records"] + new["records"]:
            rec = t02["observations"][r["record_id"]]
            self.assertEqual(rec["window"], r["raw_window"])
            self.assertEqual(rec["collected_at"], r["collected_at"])
            self.assertEqual(rec["source_version"], r["source_version"])
        # stage / fatigue / growth chain entries name their inputs and rules
        self.assertEqual(chain["stage"]["value"], "growing")
        self.assertEqual(chain["stage"]["inputs"], ["stock", "new", "momentum", "recognition"])
        self.assertEqual(chain["fatigue_risk"]["value"], "unknown")
        self.assertEqual(chain["fatigue_risk"]["inputs"], ["fatigue", "templating", "differentiation"])
        self.assertEqual(chain["growth_call"]["value"], "meaningful_growth")
        for metric in ("css_share_november_median", "github_new_repo_count_jul_nov"):
            self.assertIn(metric, chain["growth_call"]["sources"])
            self.assertTrue(chain["growth_call"]["sources"][metric]["record_ids"])

    def test_trace_includes_unknown_cell_reasons_without_inventing_records(self):
        doc = load_sample("empty_sample")
        j = table.assess(doc["key"], [], doc["now"], include_trace=True)
        self.assertIn("trace", j)
        for cell in j["trace"]["cells"]:
            self.assertEqual(cell["status"], "unknown")
            self.assertTrue(cell["unknown"])
            self.assertEqual(cell["records"], [])

    # --- protocol freeze ----------------------------------------------------------------------

    def test_protocol_is_frozen_and_hashed(self):
        protocol = tp.load_protocol()
        actual = tp.protocol_sha256()
        self.assertEqual(protocol["trend_protocol_sha256"], actual)
        self.assertEqual(len(actual), 64)
        self.assertEqual(protocol["parent_protocol_sha256"], "57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795")
        self.assertEqual(protocol["minimum_meaningful_improvement"] if "minimum_meaningful_improvement" in protocol else protocol["growth_mmi"]["min_relative_change_pct"], 10.0)

    def test_editing_the_protocol_changes_its_hash_and_check_fails(self):
        tmp = tempfile.mkdtemp(prefix="taste-t07-proto-")
        self.addCleanup(shutil.rmtree, tmp, True)
        path = os.path.join(tmp, "trend_protocol.json")
        doc = json.load(open(tp.protocol_path(), encoding="utf-8"))
        doc["thresholds"]["flat_band_pct"] = 5.0
        json.dump(doc, open(path, "w", encoding="utf-8"))
        self.assertNotEqual(tp.protocol_sha256(path), doc["trend_protocol_sha256"])
        with self.assertRaises(tp.TrendError) as caught:
            tp.load_protocol(path, check=True)
        self.assertEqual(caught.exception.code, "protocol_hash_mismatch")

    def test_protocol_cli_check_passes_on_frozen_file(self):
        import subprocess
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "trend.py"), "protocol", "--check"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("ok - trend protocol sha256=" + tp.protocol_sha256(), proc.stdout)

    # --- determinism, offline, CLI ------------------------------------------------------------

    def test_assess_is_deterministic_across_two_runs_and_hash_seeds(self):
        import subprocess
        script = (
            "import json,sys; sys.path.insert(0, %r); import replay, trend_protocol as tp; "
            "r = replay.replay_glassmorphism(%r, %r, %r); "
            "print(json.dumps(r['judgment'], sort_keys=True, ensure_ascii=False))"
        ) % (TREND, T02, T05, NOW)
        outs = []
        for seed in ("0", "1", "12345"):
            env = dict(os.environ, PYTHONHASHSEED=seed, PYTHONDONTWRITEBYTECODE="1")
            proc = subprocess.run([sys.executable, "-B", "-c", script], capture_output=True, text=True, env=env)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            outs.append(proc.stdout)
        self.assertEqual(outs[0], outs[1])
        self.assertEqual(outs[1], outs[2])
        report1 = replay.replay_glassmorphism(T02, T05, NOW)
        report2 = replay.replay_glassmorphism(T02, T05, NOW)
        self.assertEqual(report1["judgment"]["judgment_digest"], report2["judgment"]["judgment_digest"])
        self.assertEqual(json.dumps(report1["judgment"], sort_keys=True), json.dumps(report2["judgment"], sort_keys=True))

    def test_replay_makes_no_network_calls(self):
        real_socket = socket.socket
        real_urlopen = urllib.request.urlopen

        def forbidden(*args, **kwargs):
            raise AssertionError("network access attempted during offline replay")

        socket.socket = forbidden
        urllib.request.urlopen = forbidden
        try:
            report = replay.replay_glassmorphism(T02, T05, NOW)
            self.assertEqual(report["judgment"]["popularity_stage"]["value"], "growing")
        finally:
            socket.socket = real_socket
            urllib.request.urlopen = real_urlopen

    def test_modules_import_no_network_or_model_client(self):
        forbidden = {"urllib", "http", "socket", "requests", "httpx", "ssl", "ftplib", "smtplib"}
        for name in ("table.py", "cells.py", "signals.py", "trend_protocol.py", "replay.py", "trend.py"):
            path = os.path.join(TREND, name)
            tree = ast.parse(open(path, encoding="utf-8").read())
            for node in ast.walk(tree):
                names = []
                if isinstance(node, ast.Import):
                    names = [alias.name.split(".")[0] for alias in node.names]
                elif isinstance(node, ast.ImportFrom) and node.module:
                    names = [node.module.split(".")[0]]
                for imported in names:
                    self.assertNotIn(imported, forbidden, "%s imports %s" % (name, imported))
            source = open(path, encoding="utf-8").read()
            for client in ("urlopen", "socket.socket", "requests.get", "anthropic", "openai."):
                self.assertNotIn(client, source, name)

    def test_cli_assess_trace_and_replay_commands(self):
        import subprocess
        k = json.dumps(key("source_conflict"))
        sig_file = os.path.join(SAMPLES, "source_conflict.json")
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "trend.py"), "assess",
                               "--key", k, "--signals", sig_file, "--now", NOW, "--json"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        j = json.loads(proc.stdout)
        self.assertEqual(j["schema"], "harness.taste.trend/v1")
        self.assertEqual(j["growth_call"]["value"], "reported_not_trend")
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "trend.py"), "trace",
                               "--key", k, "--signals", sig_file, "--now", NOW, "--json"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        t = json.loads(proc.stdout)
        self.assertEqual(t["schema"], "harness.taste.trend.trace/v1")
        self.assertEqual(len(t["cells"]), 9)
        # lookahead through the CLI exits non-zero with the named code
        k2 = json.dumps(key("lookahead"))
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "trend.py"), "assess",
                               "--key", k2, "--signals", os.path.join(SAMPLES, "lookahead.json"),
                               "--now", NOW, "--json"],
                              capture_output=True, text=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("lookahead_refused", proc.stdout)
        # replay through trend.py
        proc = subprocess.run([sys.executable, "-B", os.path.join(TREND, "trend.py"), "replay", "--glassmorphism", "--now", NOW],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("taste-trend-ok ", proc.stdout.splitlines()[-1])

    def test_samples_are_synthetic_and_carry_expected_judgments(self):
        names = sorted(f[:-5] for f in os.listdir(SAMPLES) if f.endswith(".json"))
        self.assertEqual(names, [
            "empty_sample", "high_frequency_classic", "lookahead", "missing_demand",
            "over_adoption", "revival", "single_source", "source_conflict", "stale"])
        for name in names:
            doc = load_sample(name)
            self.assertEqual(doc["schema"], "harness.taste.trend.sample/v1")
            self.assertIn("expected", doc)
            self.assertIn("key", doc)
            self.assertIn("now", doc)

    def test_judgment_output_has_all_required_fields_and_traceable_windows(self):
        report = replay.replay_glassmorphism(T02, T05, NOW)
        j = report["judgment"]
        self.assertEqual(set(j["dimensions"].keys()), set(tp.DIMENSIONS))
        self.assertEqual(len(j["judgment_digest"]), 64)
        for d in tp.DIMENSIONS:
            cell = j["dimensions"][d]
            for field in ("status", "value", "unit", "source", "source_version", "window", "coverage",
                          "freshness", "uncertainty", "counter_evidence", "evidence_refs", "records"):
                self.assertIn(field, cell, "%s lacks %s" % (d, field))
            self.assertIn(cell["status"], tp.CELL_STATUSES)
            self.assertIn("stale", cell["freshness"])
            self.assertIn(cell["uncertainty"]["level"], ("low", "medium", "high"))
            self.assertTrue(cell["uncertainty"]["reason"])
            self.assertIsInstance(cell["counter_evidence"], list)
            self.assertIsInstance(cell["evidence_refs"], list)
        # the digest changes when an input changes
        signals = [s for s in replay.build_glassmorphism_signals(replay.load_t02(T02), replay.load_t05(T05))[0]]
        signals2 = copy.deepcopy(signals)
        signals2[0]["series"][2]["value"] = 39.0
        j2 = table.assess(j["key"], signals2, NOW)
        self.assertNotEqual(j["judgment_digest"], j2["judgment_digest"])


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
    print("taste trend tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
