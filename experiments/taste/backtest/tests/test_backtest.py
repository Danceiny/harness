#!/usr/bin/env python3
"""Tests for Taste RSI T12 (#152): event-time backtest of frozen trend predictions and source value.

Offline only: reads locked files on disk, never touches the network, a model, the wall clock or
the real ~/.harness. Standard library only; Python 3.9 compatible.

Run: python3 -B experiments/taste/backtest/tests/test_backtest.py
Prints `ok - <name>` lines and a final `taste backtest tests: N/N passed` summary.
"""
from __future__ import annotations

import ast
import copy
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
BACKTEST = os.path.dirname(HERE)
sys.path.insert(0, BACKTEST)

import backtest as bt  # noqa: E402

LEDGER = os.path.join(BACKTEST, "predictions.json")
OBSERVATIONS = os.path.join(BACKTEST, "observations.json")
LABELS = os.path.join(BACKTEST, "labels")
PROTOCOL = os.path.join(BACKTEST, "backtest_protocol.json")
SOURCES = os.path.join(BACKTEST, "sources.json")
SCRIPT = os.path.join(BACKTEST, "backtest.py")
NOW = "2026-12-24T15:00:00Z"


# --- fixture builders (hand-checked numbers) ---------------------------------------------------

def seal(doc):
    doc = copy.deepcopy(doc)
    doc.pop("ledger_sha256", None)
    doc["ledger_sha256"] = bt.ledger_sha256(doc)
    return doc


def obs(oid, metric, period, value, event_at, collected_at, source="src-a"):
    return {"id": oid, "metric": metric, "period": period, "value": value, "unit": "unit",
            "source": source, "event_at": event_at, "collected_at": collected_at}


def pred(pid, metric, period, direction, probability, method="trend", sources=("src-a",),
         issued_at="2026-01-01T00:00:00Z", due_at="2026-06-01T12:00:00Z", input_refs=(), label_source="independent_blind"):
    return {"id": pid, "issued_at": issued_at, "due_at": due_at, "audience": "public_web", "region": "global",
            "metric": metric, "period": period, "direction": direction, "probability": probability,
            "method": method, "sources": list(sources), "label_source": label_source,
            "input_refs": list(input_refs), "hypothesis": "fixture", "falsification": "fixture"}


def ledger(preds):
    return seal({"schema": bt.PREDICTIONS_SCHEMA, "ledger_version": 1, "frozen_at": "2026-01-01T00:00:00Z",
                 "amendments": [], "predictions": list(preds)})


def label(prediction_id, kind, outcome, labeled_at="2026-06-02T00:00:00Z", source="src-a", **extra):
    base = {"label_id": "lab-" + prediction_id, "prediction_id": prediction_id, "label_kind": kind,
            "outcome": outcome, "source": source, "labeled_at": labeled_at}
    if kind == "independent_blind":
        base.update({"real_human": True, "simulated": False, "synthetic": False})
    elif kind == "observed_measurement":
        base.update({"real_human": False, "simulated": False, "synthetic": False})
    elif kind == "simulated_blind":
        base.update({"real_human": False, "simulated": True, "synthetic": True})
    base.update(extra)
    return base


def base_series():
    """Metric m: 80 -> 100 at issued_at (step +25%, trend extrapolation 125 up); outcome 110 (+10%, up)."""
    return [
        obs("o0", "m", "2025-H1", 80, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
        obs("o1", "m", "2025-H2", 100, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
        obs("o2", "m", "2026-H1", 110, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
    ]


def run_fixture(preds, observations, labels, now="2026-06-02T00:00:00Z"):
    return bt.run_backtest(ledger(preds), observations, labels, now)


# --- protocol and ledger integrity -------------------------------------------------------------

class ProtocolAndLedgerTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        doc = bt.load_protocol()
        self.assertEqual(doc["schema"], bt.PROTOCOL_SCHEMA)
        self.assertEqual(doc["backtest_protocol_sha256"], bt.protocol_sha256())
        self.assertEqual(doc["usefulness_rule"]["min_brier_improvement"], 0.05)
        self.assertEqual(doc["direction_rule"]["flat_band_pct"], 2.0)
        self.assertEqual(doc["lookahead"] if "lookahead" in doc else doc["time_rules"]["input_admissible_at_T"],
                         "event_at <= T AND collected_at <= T (a future event or a record not yet collected cannot be read)")

    def test_editing_the_protocol_changes_its_hash_and_load_fails(self):
        tmp = tempfile.mkdtemp(prefix="taste-t12-proto-")
        self.addCleanup(shutil.rmtree, tmp, True)
        path = os.path.join(tmp, "backtest_protocol.json")
        doc = json.load(open(PROTOCOL, encoding="utf-8"))
        doc["usefulness_rule"]["min_brier_improvement"] = 0.0001
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(doc, handle)
        with self.assertRaises(bt.BacktestError) as ctx:
            bt.load_protocol(path)
        self.assertEqual(ctx.exception.code, "protocol_hash_mismatch")

    def test_locked_ledger_sha256_matches_and_is_frozen(self):
        doc = json.load(open(LEDGER, encoding="utf-8"))
        self.assertEqual(doc["schema"], bt.PREDICTIONS_SCHEMA)
        self.assertEqual(doc["ledger_sha256"], bt.ledger_sha256(doc))
        self.assertEqual(doc["ledger_version"], 1)
        self.assertEqual(doc["amendments"], [])
        self.assertEqual(doc["protocol_sha256"], bt.protocol_sha256())
        for p in doc["predictions"]:
            for field in ("id", "issued_at", "due_at", "audience", "region", "metric", "direction",
                          "probability", "horizon", "falsification", "sources", "method", "label_source"):
                if field == "horizon":
                    self.assertTrue(p.get("due_at"), p["id"])
                    continue
                self.assertIn(field, p, "%s missing %s" % (p["id"], field))
            self.assertIn(p["direction"], ("up", "down", "flat"))
            self.assertTrue(0.0 <= p["probability"] <= 1.0)
            self.assertIn(p["method"], ("trend_extrapolation", "constant", "trend"))
            self.assertIn(p["label_source"], ("independent_blind", "observed_measurement", "none"))
            self.assertIn("falsification", p)
            self.assertTrue(len(p["falsification"]) > 20)

    def test_editing_a_prediction_in_place_changes_hash_and_backtest_refuses(self):
        doc = json.load(open(LEDGER, encoding="utf-8"))
        original_hash = doc["ledger_sha256"]
        original_text = open(LEDGER, encoding="utf-8").read()
        edited = copy.deepcopy(doc)
        target = [p for p in edited["predictions"] if p["id"] == "p-github-julnov-remeasure-2026"][0]
        target["probability"] = 0.99  # post-hoc edit after seeing the outcome
        self.assertNotEqual(bt.ledger_sha256(edited), original_hash)
        observations = bt.load_observations()
        labels = bt.load_labels()
        with self.assertRaises(bt.BacktestError) as ctx:
            bt.run_backtest(edited, observations, labels, NOW)
        self.assertEqual(ctx.exception.code, "ledger_hash_mismatch")
        # the original frozen text stands: the file on disk is unchanged and still verifies
        self.assertEqual(open(LEDGER, encoding="utf-8").read(), original_text)
        self.assertEqual(bt.verify_ledger(doc), original_hash)

    def test_amend_creates_new_version_keeps_original_and_backtest_scores_original(self):
        doc = json.load(open(LEDGER, encoding="utf-8"))
        snapshot = copy.deepcopy(doc)
        amended = bt.amend_ledger(
            doc, [{"amendment_id": "am-1", "prediction_id": "p-supply-wp-template-copies-trend-2026-12-24",
                   "reason": "the trend polarity was arguable after the fact; recorded, not scored",
                   "changes": {"direction": "down", "probability": 0.45}}],
            "2026-12-24T16:00:00Z")
        self.assertEqual(doc, snapshot, "amend must not modify the input ledger")
        self.assertEqual(amended["ledger_version"], 2)
        self.assertEqual(amended["amended_at"], "2026-12-24T16:00:00Z")
        self.assertEqual(len(amended["amendments"]), 1)
        entry = amended["amendments"][0]
        self.assertEqual(entry["reason"], "the trend polarity was arguable after the fact; recorded, not scored")
        self.assertEqual(entry["changes"]["direction"], {"from": "up", "to": "down"})
        self.assertEqual(entry["original"]["direction"], "up")
        self.assertEqual(entry["amended_prediction"]["direction"], "down")
        self.assertNotEqual(amended["ledger_sha256"], doc["ledger_sha256"])
        self.assertEqual(bt.verify_ledger(amended), amended["ledger_sha256"])
        # the frozen predictions array is unchanged, and the backtest scores the original
        by_id = {p["id"]: p for p in amended["predictions"]}
        self.assertEqual(by_id["p-supply-wp-template-copies-trend-2026-12-24"]["direction"], "up")
        obs_doc = bt.load_observations()
        labels = bt.load_labels()
        r_orig = bt.run_backtest(doc, obs_doc, labels, NOW)
        r_amend = bt.run_backtest(amended, obs_doc, labels, NOW)
        self.assertEqual(r_amend["ledger_version"], 2)
        self.assertEqual(len(r_amend["amendments_ignored"]), 1)
        self.assertEqual(r_amend["predictions"], r_orig["predictions"])
        self.assertEqual(r_amend["counts"], r_orig["counts"])
        self.assertEqual(r_amend["aggregates"], r_orig["aggregates"])
        amended_item = [r for r in r_amend["predictions"] if r["id"] == "p-supply-wp-template-copies-trend-2026-12-24"][0]
        self.assertEqual(amended_item["direction"], "up")
        self.assertEqual(amended_item["probability"], 0.4)
        self.assertEqual(amended_item["status"], "expired_no_label")

    def test_amend_refuses_frozen_identity_field_and_in_place_out(self):
        doc = json.load(open(LEDGER, encoding="utf-8"))
        for field, value in (("due_at", "2026-12-31T00:00:00Z"), ("issued_at", "2027-01-01T00:00:00Z"),
                             ("method", "constant"), ("sources", ["github-search"])):
            with self.assertRaises(bt.BacktestError) as ctx:
                bt.amend_ledger(doc, [{"prediction_id": "p-github-julnov-remeasure-2026", "reason": "x",
                                       "changes": {field: value}}], "2026-12-24T16:00:00Z")
            self.assertEqual(ctx.exception.code, "amendment_invalid", field)
        with self.assertRaises(bt.BacktestError) as ctx:
            bt.amend_ledger(doc, [{"prediction_id": "p-github-julnov-remeasure-2026", "reason": " ",
                                   "changes": {"probability": 0.5}}], "2026-12-24T16:00:00Z")
        self.assertEqual(ctx.exception.code, "amendment_invalid")
        # CLI: --out equal to --ledger is refused and the ledger is untouched
        before = open(LEDGER, encoding="utf-8").read()
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "amend", "--ledger", LEDGER, "--out", LEDGER,
                               "--at", "2026-12-24T16:00:00Z",
                               "--amend", "p-github-julnov-remeasure-2026=probability=0.5|test"],
                              capture_output=True, text=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("amend_in_place_refused", proc.stdout)
        self.assertEqual(open(LEDGER, encoding="utf-8").read(), before)

    def test_amend_cli_writes_new_file_and_keeps_ledger_untouched(self):
        tmp = tempfile.mkdtemp(prefix="taste-t12-amend-")
        self.addCleanup(shutil.rmtree, tmp, True)
        out = os.path.join(tmp, "predictions.v2.json")
        before = open(LEDGER, encoding="utf-8").read()
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "amend", "--ledger", LEDGER, "--out", out,
                               "--at", "2026-12-24T16:00:00Z", "--json",
                               "--amend", "p-github-julnov-remeasure-2026=probability=0.5|recorded reason"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        info = json.loads(proc.stdout)
        self.assertTrue(info["ok"])
        self.assertEqual(info["ledger_version"], 2)
        self.assertEqual(info["original_ledger_sha256"], json.load(open(LEDGER))["ledger_sha256"])
        self.assertEqual(open(LEDGER, encoding="utf-8").read(), before)
        v2 = json.load(open(out, encoding="utf-8"))
        self.assertEqual(bt.verify_ledger(v2), info["ledger_sha256"])
        self.assertEqual(v2["amendments"][0]["changes"]["probability"], {"from": 0.8, "to": 0.5})


# --- lookahead and time rules ------------------------------------------------------------------

class LookaheadTest(unittest.TestCase):
    def test_lookahead_refused_when_input_collected_after_issued_at(self):
        observations = base_series()
        preds = [pred("p1", "m", "2026-H1", "up", 0.8, input_refs=["o1"])]
        # the prediction says it read o1 at issued_at 2026-01-01, but o1 is collected 2026-03-01
        observations = [copy.deepcopy(o) for o in observations]
        observations[1]["collected_at"] = "2026-03-01T00:00:00Z"
        labels = [label("p1", "independent_blind", "up")]
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture(preds, observations, labels)
        self.assertEqual(ctx.exception.code, "lookahead_refused")

    def test_lookahead_refused_when_input_evented_after_issued_at(self):
        observations = [copy.deepcopy(o) for o in base_series()]
        observations[1]["event_at"] = "2026-02-01T00:00:00Z"
        observations[1]["collected_at"] = "2026-02-01T00:00:00Z"
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8, input_refs=["o1"])], observations,
                        [label("p1", "independent_blind", "up")])
        self.assertEqual(ctx.exception.code, "lookahead_refused")

    def test_a_later_input_is_not_used_for_the_baseline_even_without_input_refs(self):
        observations = base_series()
        # a third point arrives before issued_at? no: it arrives after issued_at; the baseline series at
        # issued_at must ignore it (event_at 2026-03-01 > issued_at 2026-01-01)
        observations = [copy.deepcopy(o) for o in observations]
        observations.append(obs("late", "m", "2026-Q1", 500, "2026-03-01T00:00:00Z", "2026-03-01T00:00:00Z"))
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], observations,
                             [label("p1", "independent_blind", "up", labeled_at="2026-06-02T00:00:00Z")])
        item = result["predictions"][0]
        self.assertEqual([s["observation_id"] for s in item["series_at_issue"]], ["o0", "o1"])
        self.assertEqual(item["baselines"]["trend_extrapolation"]["value"], 125.0)
        self.assertEqual(item["baselines"]["trend_extrapolation"]["direction"], "up")

    def test_lookahead_refused_when_outcome_only_available_after_due_at(self):
        observations = base_series()
        # outcome o2 collected two days after due_at: a value published after due_at cannot be the outcome
        observations[2]["collected_at"] = "2026-06-03T06:00:00Z"
        labels = [label("p1", "independent_blind", "up", labeled_at="2026-06-04T00:00:00Z")]
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], observations, labels, now="2026-06-05T00:00:00Z")
        self.assertEqual(ctx.exception.code, "lookahead_refused")

    def test_outcome_is_read_at_due_at_and_never_from_a_later_publication(self):
        observations = base_series()
        # o2 is available at due_at (2026-06-01T06:00Z <= due_at 12:00Z, value 110 -> up);
        # o3 is a later publication (2026-06-02) with a different value 90 (down) that must NOT be used
        observations.append(obs("o3", "m", "2026-H1", 90, "2026-06-02T00:00:00Z", "2026-06-02T00:00:00Z"))
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], observations,
                             [label("p1", "independent_blind", "up")])
        item = result["predictions"][0]
        self.assertEqual(item["outcome"]["observation_id"], "o2")
        self.assertEqual(item["outcome"]["value"], 110.0)
        self.assertEqual(item["outcome"]["realized_direction"], "up")
        self.assertEqual(item["status"], "scored")

    def test_outcome_known_at_issue_is_not_a_prospective_prediction(self):
        observations = [
            obs("o0", "m", "2025-H1", 80, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("o1", "m", "2025-H2", 100, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            # the outcome was already collected before issued_at 2026-01-01
            obs("o2", "m", "2026-H1", 110, "2025-12-20T00:00:00Z", "2025-12-20T00:00:00Z"),
        ]
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], observations, [])
        item = result["predictions"][0]
        self.assertEqual(item["status"], "outcome_known_at_issue")
        self.assertFalse(item["scored"])
        self.assertEqual(result["counts"]["outcome_known_at_issue"], 1)
        self.assertEqual(result["counts"]["scored"], 0)

    def test_prediction_issued_after_now_refused(self):
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8, issued_at="2026-06-02T00:00:01Z")],
                        base_series(), [], now="2026-06-02T00:00:00Z")
        self.assertEqual(ctx.exception.code, "prediction_issued_after_now")

    def test_unknown_input_ref_refused(self):
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8, input_refs=["nope"])], base_series(), [])
        self.assertEqual(ctx.exception.code, "unknown_observation_ref")


# --- baselines, Brier, log loss ----------------------------------------------------------------

class ScoringTest(unittest.TestCase):
    def test_baselines_constant_and_trend_extrapolation_hand_checked(self):
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(),
                             [label("p1", "independent_blind", "up")])
        item = result["predictions"][0]
        self.assertEqual(item["reference"]["observation_id"], "o1")
        self.assertEqual(item["reference"]["value"], 100.0)
        self.assertEqual(item["baselines"]["constant"]["direction"], "flat")
        self.assertEqual(item["baselines"]["constant"]["value"], 100.0)
        # last step at issued_at: (100 - 80) / 80 * 100 = +25.0%; projection 100 * 1.25 = 125.0
        te = item["baselines"]["trend_extrapolation"]
        self.assertEqual(te["last_step_pct"], 25.0)
        self.assertEqual(te["value"], 125.0)
        self.assertEqual(te["direction"], "up")
        self.assertEqual(te["from_observation_id"], "o0")

    def test_trend_extrapolation_unknown_when_fewer_than_two_points(self):
        observations = [
            obs("o1", "m", "2025-H2", 100, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("o2", "m", "2026-H1", 110, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], observations,
                             [label("p1", "independent_blind", "up")])
        item = result["predictions"][0]
        self.assertTrue(bt.is_unknown(item["baselines"]["trend_extrapolation"]))
        self.assertEqual(item["baselines"]["trend_extrapolation"]["unknown"], "fewer_than_two_points_at_issued_at")
        self.assertIsNone(item["scores"]["trend_extrapolation"]["brier"])
        self.assertFalse(item["scores"]["useful"], "useful requires BOTH baselines computable")

    def test_brier_and_log_loss_hand_computed(self):
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(),
                             [label("p1", "independent_blind", "up")])
        item = result["predictions"][0]
        # realized up == predicted up -> y = 1; prediction p = 0.8
        self.assertEqual(item["outcome"]["y"], 1)
        # Brier = (0.8 - 1)^2 = 0.04
        self.assertAlmostEqual(item["scores"]["prediction"]["brier"], 0.04, places=9)
        # log loss = -ln(0.8) = 0.223143551...
        self.assertAlmostEqual(item["scores"]["prediction"]["log_loss"], 0.223143551314, places=6)
        # constant (flat != up): P = 0 -> Brier 1.0, log loss -ln(clip=0.01) = 4.605170...
        self.assertAlmostEqual(item["scores"]["constant"]["brier"], 1.0, places=9)
        self.assertAlmostEqual(item["scores"]["constant"]["log_loss"], 4.605170186, places=6)
        # trend_extrapolation (up == up): P = 1 -> Brier 0.0, log loss -ln(0.99) = 0.01005...
        self.assertAlmostEqual(item["scores"]["trend_extrapolation"]["brier"], 0.0, places=9)
        self.assertAlmostEqual(item["scores"]["trend_extrapolation"]["log_loss"], 0.010050336, places=6)

    def test_brier_hand_computed_when_wrong_y0(self):
        # realized down (110 -> wait: use outcome 90 from reference 100 -> -10% -> down), predicted up p=0.7
        observations = base_series()
        observations[2]["value"] = 90
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.7)], observations,
                             [label("p1", "independent_blind", "down")])
        item = result["predictions"][0]
        self.assertEqual(item["outcome"]["y"], 0)
        self.assertAlmostEqual(item["scores"]["prediction"]["brier"], 0.49, places=9)  # (0.7 - 0)^2
        self.assertAlmostEqual(item["scores"]["prediction"]["log_loss"], -__import__("math").log(0.3), places=6)
        # base probability = P(baseline direction == predicted direction): constant flat != up -> 0,
        # y=0 -> Brier (0-0)^2 = 0.0; trend_extrapolation up == up -> 1, y=0 -> Brier (1-0)^2 = 1.0
        self.assertAlmostEqual(item["scores"]["constant"]["brier"], 0.0, places=9)
        self.assertAlmostEqual(item["scores"]["trend_extrapolation"]["brier"], 1.0, places=9)

    def test_usefulness_requires_beating_both_baselines_by_margin(self):
        # case 1: beats constant (1.0) but ties trend_extrapolation (0.0) -> not useful
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(),
                             [label("p1", "independent_blind", "up")])
        self.assertFalse(result["predictions"][0]["scores"]["useful"])
        # case 2: beats both: trend extrapolation is flat (step +1%), realized up (+10%), p=0.9
        observations = [
            obs("o0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("o1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("o2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.9)], observations,
                             [label("p1", "independent_blind", "up")])
        item = result["predictions"][0]
        self.assertEqual(item["baselines"]["trend_extrapolation"]["direction"], "flat")
        self.assertEqual(item["outcome"]["realized_direction"], "up")
        # pred brier (0.9-1)^2 = 0.01; constant flat -> 1.0; trend_extrapolation flat -> 1.0; margin 0.05
        self.assertAlmostEqual(item["scores"]["prediction"]["brier"], 0.01, places=9)
        self.assertAlmostEqual(item["scores"]["beats_constant_by"], 0.99, places=6)
        self.assertAlmostEqual(item["scores"]["beats_trend_extrapolation_by"], 0.99, places=6)
        self.assertTrue(item["scores"]["useful"])
        # case 3: margin not met: both baselines are wrong (brier 1.0), predicted up with p=0.02,
        # realized up (y=1) -> prediction brier (0.02-1)^2 = 0.9604; improvement 0.0396 < 0.05 -> not useful
        result2 = run_fixture([pred("p1", "m", "2026-H1", "up", 0.02)], observations,
                              [label("p1", "independent_blind", "up")])
        item2 = result2["predictions"][0]
        self.assertAlmostEqual(item2["scores"]["prediction"]["brier"], 0.9604, places=9)
        self.assertAlmostEqual(item2["scores"]["beats_constant_by"], 0.0396, places=9)
        self.assertFalse(item2["scores"]["useful"], "improvement below min_brier_improvement is not useful")


# --- calibration and coverage ------------------------------------------------------------------

class CalibrationCoverageTest(unittest.TestCase):
    def _tiny(self):
        # four scored predictions: (p, y) = (0.95, 1), (0.85, 1), (0.75, 0), (0.65, 0)
        preds, observations, labels = [], [], []
        specs = [("p1", 0.95, 1, 110), ("p2", 0.85, 1, 110), ("p3", 0.75, 0, 90), ("p4", 0.65, 0, 90)]
        for pid, prob, y, outcome in specs:
            metric = "m-" + pid
            preds.append(pred(pid, metric, "2026-H1", "up", prob))
            observations.extend([
                obs(pid + "-o0", metric, "2025-H2", 100, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
                obs(pid + "-o1", metric, "2026-H1", outcome, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
            ])
            labels.append(label(pid, "independent_blind", "up" if y else "down"))
        # reference is 100 (2025-H2, admissible at issued_at); outcome is the 2026-H1 value
        result = run_fixture(preds, observations, labels)
        return result

    def test_calibration_ece_and_decomposition_on_tiny_fixture(self):
        result = self._tiny()
        cal = bt.calibration(result)
        self.assertEqual(cal["n_scored"], 4)
        self.assertTrue(cal["small_n"], "N < 20 must be flagged small_n")
        # bins: [0.6,0.7): p=0.65 y=0 -> mean_p 0.65, mean_y 0.0, gap 0.65, n=1
        #       [0.7,0.8): p=0.75 y=0 -> mean_p 0.75, mean_y 0.0, gap 0.75, n=1
        #       [0.8,0.9): p=0.85 y=1 -> gap 0.15, n=1
        #       [0.9,1.0]: p=0.95 y=1 -> gap 0.05, n=1
        self.assertEqual([(b["lo"], b["hi"], b["n"]) for b in cal["bins"]],
                         [(0.6, 0.7, 1), (0.7, 0.8, 1), (0.8, 0.9, 1), (0.9, 1.0, 1)])
        # ECE = (0.65 + 0.75 + 0.15 + 0.05) / 4 = 1.60 / 4 = 0.40
        self.assertAlmostEqual(cal["ece"], 0.40, places=6)
        self.assertAlmostEqual(cal["mce"], 0.75, places=6)
        # Brier = ((0.95-1)^2 + (0.85-1)^2 + (0.75-0)^2 + (0.65-0)^2) / 4
        #       = (0.0025 + 0.0225 + 0.5625 + 0.4225) / 4 = 1.01 / 4 = 0.2525
        self.assertAlmostEqual(cal["brier"], 0.2525, places=8)
        dec = cal["brier_decomposition"]
        # one member per bin: reliability = sum (1/4) * (mean_p - mean_y)^2 = 1.01/4 = 0.2525
        self.assertAlmostEqual(dec["reliability"], 0.2525, places=6)
        # base rate = 0.5; resolution = (1/4)*(0.25 + 0.25 + 0.25 + 0.25) = 0.25
        self.assertAlmostEqual(dec["base_rate"], 0.5, places=6)
        self.assertAlmostEqual(dec["resolution"], 0.25, places=6)
        self.assertAlmostEqual(dec["uncertainty"], 0.25, places=6)
        # identity: reliability + within_bin_spread - resolution + uncertainty == brier
        self.assertAlmostEqual(dec["sum_check"], cal["brier"], places=6)
        self.assertAlmostEqual(dec["within_bin_spread"], 0.0, places=6)

    def test_calibration_empty_when_no_scored_predictions(self):
        result = run_fixture([], [], [])
        cal = bt.calibration(result)
        self.assertEqual(cal["n_scored"], 0)
        self.assertIsNone(cal["ece"])
        self.assertTrue(bt.is_unknown(cal["by_kind"]["independent_blind"]["note"]) or cal["bins"] == [])

    def test_coverage_counts_due_labeled_expired_not_due(self):
        observations = base_series()
        preds = [
            pred("p-labeled", "m", "2026-H1", "up", 0.8),                                          # scored (real)
            pred("p-unlabeled", "m2", "2026-H1", "up", 0.6),                                       # due, no label
            pred("p-sim", "m3", "2026-H1", "up", 0.6),                                             # due, simulated_blind
            pred("p-future", "m", "2027-H1", "up", 0.6, due_at="2027-06-01T00:00:00Z"),           # not due
        ]
        observations = observations + [
            obs("m2-o1", "m2", "2025-H2", 10, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("m2-o2", "m2", "2026-H1", 12, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
            obs("m3-o1", "m3", "2025-H2", 10, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("m3-o2", "m3", "2026-H1", 12, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        labels = [label("p-labeled", "independent_blind", "up"),
                  label("p-sim", "simulated_blind", "up"),
                  label("p-future", "independent_blind", "up")]
        result = run_fixture(preds, observations, labels)
        c = result["counts"]
        self.assertEqual(c["total"], 4)
        self.assertEqual(c["due"], 3)
        self.assertEqual(c["labeled_real"], 1)
        self.assertEqual(c["labeled_real_independent_blind"], 1)
        self.assertEqual(c["labeled_real_observed_measurement"], 0)
        self.assertEqual(c["expired_no_label"], 1)
        self.assertEqual(c["simulated_only"], 1)
        self.assertEqual(c["unknown_no_label"], 2)
        self.assertEqual(c["not_due"], 1)
        self.assertEqual(c["scored"], 1)
        cov = result["coverage"]
        self.assertAlmostEqual(cov["usable_label_coverage"], 1 / 3.0, places=6)
        self.assertAlmostEqual(cov["real_independent_blind_coverage"], 1 / 3.0, places=6)
        status = {r["id"]: r["status"] for r in result["predictions"]}
        self.assertEqual(status, {"p-labeled": "scored", "p-unlabeled": "expired_no_label",
                                  "p-sim": "simulated_only", "p-future": "not_due"})
        # the unlabeled and simulated predicates are unknown, not counted correct or wrong
        unlabeled = [r for r in result["predictions"] if r["id"] == "p-unlabeled"][0]
        self.assertTrue(bt.is_unknown(unlabeled["label"]["outcome"]))
        self.assertFalse(unlabeled["scored"])
        self.assertEqual(result["aggregates"]["all_scored"]["n"], 1)


# --- labels and decision -----------------------------------------------------------------------

class LabelsDecisionTest(unittest.TestCase):
    def test_simulated_blind_label_is_never_validated(self):
        # realized up; prediction beats both baselines (trend extrapolation flat, constant flat) -> a
        # real independent_blind label would validate it; a simulated_blind label must not
        observations = [
            obs("o0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("o1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("o2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        real = run_fixture([pred("p1", "m", "2026-H1", "up", 0.9)], observations,
                           [label("p1", "independent_blind", "up")], now="2026-06-02T00:00:00Z")
        self.assertEqual(real["predictions"][0]["status"], "scored")
        self.assertTrue(real["predictions"][0]["scores"]["useful"])
        self.assertEqual(bt.decide(real)["decision"], "keep_trend_method")
        self.assertEqual(bt.decide(real)["validated"], ["p1"])
        sim = run_fixture([pred("p1", "m", "2026-H1", "up", 0.9)], observations,
                          [label("p1", "simulated_blind", "up")], now="2026-06-02T00:00:00Z")
        item = sim["predictions"][0]
        self.assertEqual(item["status"], "simulated_only")
        self.assertFalse(item["scored"])
        self.assertNotIn("scores", item)
        self.assertEqual(sim["counts"]["labeled_real"], 0)
        self.assertEqual(sim["aggregates"]["all_scored"]["n"], 0)
        self.assertIsNone(sim["aggregates"]["all_scored"]["prediction"]["brier"])
        d = bt.decide(sim)
        self.assertEqual(d["validated"], [])
        self.assertEqual(d["refuted"], [])
        self.assertEqual(d["decision"], "insufficient_evidence")
        self.assertFalse(d["declared_valid"])
        self.assertFalse(d["prediction_useful"])
        self.assertEqual(d["simulated_only"], ["p1"])

    def test_simulated_label_must_be_marked_simulated(self):
        bad = label("p1", "simulated_blind", "up")
        bad["simulated"] = False
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(), [bad])
        self.assertEqual(ctx.exception.code, "simulated_label_not_marked")

    def test_independent_blind_label_must_be_real(self):
        for patch in ({"real_human": False}, {"simulated": True}, {"synthetic": True}):
            bad = label("p1", "independent_blind", "up")
            bad.update(patch)
            with self.assertRaises(bt.BacktestError) as ctx:
                run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(), [bad])
            self.assertEqual(ctx.exception.code, "independent_label_not_real", patch)

    def test_observed_measurement_is_real_but_never_validated(self):
        observations = [
            obs("o0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("o1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("o2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        lab = label("p1", "observed_measurement", "up", observed_direction="up", outcome_observation_id="o2")
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.9)], observations, [lab])
        item = result["predictions"][0]
        self.assertEqual(item["status"], "scored")
        self.assertEqual(item["label"]["label_kind"], "observed_measurement")
        self.assertTrue(item["scores"]["useful"])
        self.assertEqual(result["counts"]["labeled_real"], 1)
        self.assertEqual(result["counts"]["labeled_real_observed_measurement"], 1)
        self.assertEqual(result["counts"]["labeled_real_independent_blind"], 0)
        d = bt.decide(result)
        self.assertEqual(d["validated"], [], "an observed measurement is not a blind aesthetic judgment")
        self.assertEqual(d["decision"], "insufficient_evidence")
        self.assertFalse(d["declared_valid"])
        self.assertEqual(d["observed_measurement_scored"], ["p1"])

    def test_observed_measurement_not_real_or_mismatched_refused(self):
        lab = label("p1", "observed_measurement", "up")
        lab["simulated"] = True
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(), [lab])
        self.assertEqual(ctx.exception.code, "observed_measurement_not_real")
        lab2 = label("p1", "observed_measurement", "down", observed_direction="down")
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(), [lab2])
        self.assertEqual(ctx.exception.code, "label_outcome_mismatch")
        lab3 = label("p1", "observed_measurement", "up", outcome_observation_id="o0")
        with self.assertRaises(bt.BacktestError) as ctx:
            run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(), [lab3])
        self.assertEqual(ctx.exception.code, "label_outcome_mismatch")

    def test_decision_drop_when_real_independent_blind_loses_to_baseline(self):
        # realized up, prediction up p=0.8: beats constant (1.0) but ties trend_extrapolation (0.0) -> not useful
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.8)], base_series(),
                             [label("p1", "independent_blind", "up")])
        d = bt.decide(result)
        self.assertEqual(d["refuted"], ["p1"])
        self.assertEqual(d["validated"], [])
        self.assertEqual(d["decision"], "drop_trend_method")
        self.assertFalse(d["declared_valid"])
        self.assertFalse(d["method_beats_both_baselines"])

    def test_decision_insufficient_without_independent_blind(self):
        result = run_fixture([pred("p1", "m", "2026-H1", "up", 0.9)],
                             [obs("o0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
                              obs("o1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
                              obs("o2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z")],
                             [label("p1", "observed_measurement", "up", observed_direction="up",
                                    outcome_observation_id="o2")])
        d = bt.decide(result)
        self.assertEqual(d["decision"], "insufficient_evidence")
        self.assertFalse(d["declared_valid"])

    def test_decision_keep_requires_method_level_margin(self):
        # two real independent_blind predictions that are useful individually and on trend method
        observations = [
            obs("m1-o0", "m1", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("m1-o1", "m1", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("m1-o2", "m1", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
            obs("m2-o0", "m2", "2025-H1", 50, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z"),
            obs("m2-o1", "m2", "2025-H2", 50.5, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z"),
            obs("m2-o2", "m2", "2026-H1", 56, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z"),
        ]
        preds = [pred("p1", "m1", "2026-H1", "up", 0.9), pred("p2", "m2", "2026-H1", "up", 0.9)]
        labels = [label("p1", "independent_blind", "up"), label("p2", "independent_blind", "up")]
        result = run_fixture(preds, observations, labels)
        d = bt.decide(result)
        self.assertEqual(d["validated"], ["p1", "p2"])
        self.assertEqual(d["decision"], "keep_trend_method")
        self.assertTrue(d["declared_valid"])
        self.assertTrue(d["prediction_useful"])


# --- leave-one-source-out and cost -------------------------------------------------------------

class SourceValueTest(unittest.TestCase):
    def test_leave_one_source_out_marginal_value_and_low_value(self):
        observations = [
            obs("a0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z", "src-a"),
            obs("a1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z", "src-a"),
            obs("a2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z", "src-a"),
            obs("b0", "n", "2025-H1", 10, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z", "src-b"),
            obs("b1", "n", "2025-H2", 11, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z", "src-b"),
            obs("b2", "n", "2026-H1", 12, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z", "src-b"),
            obs("c0", "k", "2025-H2", 5, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z", "src-c"),  # not used by any prediction
        ]
        preds = [
            pred("p-a", "m", "2026-H1", "up", 0.9, sources=["src-a"]),
            pred("p-b", "n", "2026-H1", "up", 0.9, sources=["src-b"]),
            pred("p-future", "m", "2027-H1", "up", 0.7, sources=["src-a"], due_at="2027-06-01T00:00:00Z"),
        ]
        labels = [label("p-a", "independent_blind", "up", source="src-a"),
                  label("p-b", "independent_blind", "up", source="src-b")]
        costs = {
            "src-a": {"requests": 4, "ledger_bytes": 4000, "total_bytes": 4000, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0},
            "src-b": {"requests": 2, "ledger_bytes": 2000, "total_bytes": 2000, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0},
            "src-c": {"requests": 9, "ledger_bytes": 9000, "total_bytes": 9000, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0},
        }
        doc = ledger(preds)
        sv = bt.source_value(doc, observations, labels, "2026-06-02T00:00:00Z", costs=costs)
        rows = {r["source"]: r for r in sv["sources"]}
        self.assertEqual(sorted(rows), ["src-a", "src-b"])
        # src-a: removing it loses p-a (real labeled scored brier 0.01 -> no scored real predictions)
        a = rows["src-a"]
        self.assertFalse(a["marginal_value"]["zero_marginal_value"])
        self.assertEqual(a["marginal_value"]["scored_lost"], ["p-a"])
        self.assertEqual(a["marginal_value"]["real_labeled_due_lost"], 1)
        # p-b stays scored with the same brier 0.01, so the mean brier is unchanged (delta 0.0), but
        # a real labeled prediction was lost -> not zero marginal value
        self.assertAlmostEqual(a["marginal_value"]["brier_delta_if_removed"], 0.0, places=6)
        self.assertFalse(a["low_value"])
        self.assertEqual(a["marginal_value"]["scored_gained"], [])
        # p-a (scored) and p-future (not due) lose their reference when src-a is removed
        self.assertEqual(a["marginal_value"]["reference_lost"], ["p-a", "p-future"])
        # src-b: removing it loses p-b too
        b = rows["src-b"]
        self.assertFalse(b["marginal_value"]["zero_marginal_value"])
        self.assertEqual(b["marginal_value"]["scored_lost"], ["p-b"])
        # a source used only by a not-due prediction is zero marginal value today
        observations2 = [o for o in observations if o["source"] != "src-a"] + [
            obs("z0", "m", "2025-H2", 100, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z", "src-z")]
        preds2 = [pred("p-b", "n", "2026-H1", "up", 0.9, sources=["src-b"]),
                  pred("p-future", "m", "2027-H1", "up", 0.7, sources=["src-a"], due_at="2027-06-01T00:00:00Z")]
        costs2 = {"src-a": {"requests": 1, "ledger_bytes": 100, "total_bytes": 100, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0},
                  "src-b": {"requests": 1, "ledger_bytes": 100, "total_bytes": 100, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0}}
        labels2 = [label("p-b", "independent_blind", "up", source="src-b")]
        sv2 = bt.source_value(ledger(preds2), observations2, labels2, "2026-06-02T00:00:00Z", costs=costs2)
        rows2 = {r["source"]: r for r in sv2["sources"]}
        self.assertTrue(rows2["src-a"]["marginal_value"]["zero_marginal_value"])
        self.assertTrue(rows2["src-a"]["low_value"], "zero marginal value with positive cost -> low_value")
        self.assertEqual(rows2["src-a"]["used_only_by_not_due"], ["p-future"])
        self.assertIn("src-a", sv2["low_value_sources"])
        self.assertNotIn("src-b", sv2["low_value_sources"])

    def test_leave_one_source_out_changes_brier_when_second_source_also_covers_metric(self):
        observations = [
            obs("a0", "m", "2025-H1", 100, "2025-06-30T23:59:59Z", "2025-07-01T00:00:00Z", "src-a"),
            obs("a1", "m", "2025-H2", 101, "2025-12-31T23:59:59Z", "2025-12-31T23:59:59Z", "src-a"),
            # src-b re-measures 2025-H2 later (collected 2026-01-01T00:00:00Z == issued_at) at 130
            obs("b1", "m", "2025-H2", 130, "2025-12-31T23:59:59Z", "2026-01-01T00:00:00Z", "src-b"),
            obs("o2", "m", "2026-H1", 111, "2026-06-01T06:00:00Z", "2026-06-01T06:00:00Z", "src-outcome"),
        ]
        preds = [pred("p1", "m", "2026-H1", "up", 0.9, sources=["src-a", "src-b"])]
        labels = [label("p1", "independent_blind", "up", source="src-label")]
        costs = {"src-a": {"requests": 1, "ledger_bytes": 10, "total_bytes": 10, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0},
                 "src-b": {"requests": 1, "ledger_bytes": 10, "total_bytes": 10, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0}}
        sv = bt.source_value(ledger(preds), observations, labels, "2026-06-02T00:00:00Z", costs=costs)
        rows = {r["source"]: r for r in sv["sources"]}
        # base: reference 130 (src-b, same period re-measured later), outcome 111 -> down, predicted up -> brier 0.81
        self.assertAlmostEqual(sv["base_scored_brier"], 0.81, places=6)
        # removing src-a: reference is still 130, outcome still 111 -> same brier 0.81 -> delta 0.0
        self.assertAlmostEqual(rows["src-a"]["marginal_value"]["brier_delta_if_removed"], 0.0, places=6)
        self.assertTrue(rows["src-a"]["marginal_value"]["zero_marginal_value"])
        # removing src-b: reference falls back to 101 -> outcome 111 is up (+9.9%), predicted up -> brier 0.01
        self.assertAlmostEqual(rows["src-b"]["marginal_value"]["scored_brier"], 0.01, places=6)
        self.assertAlmostEqual(rows["src-b"]["marginal_value"]["brier_delta_if_removed"], 0.01 - 0.81, places=6)
        self.assertFalse(rows["src-b"]["marginal_value"]["zero_marginal_value"])
        self.assertEqual(rows["src-b"]["marginal_value"]["outcomes_changed"], [])

    def test_per_source_cost_from_fixture_ledger(self):
        tmp = tempfile.mkdtemp(prefix="taste-t12-cost-")
        self.addCleanup(shutil.rmtree, tmp, True)
        demo = os.path.join(tmp, "collector", "demo", "state")
        supply = os.path.join(tmp, "supply", "snapshots", "2026-12-24")
        os.makedirs(demo)
        os.makedirs(supply)
        rows = [
            {"source": "github-search", "bytes": 1000, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0},
            {"source": "github-search", "bytes": 250, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0},
            {"source": "npm-search", "bytes": 60, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0},
            {"source": "npm-search", "bytes": 40, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0},
            {"source": "npm-search", "bytes": 10, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0},
        ]
        with open(os.path.join(demo, "ledger.jsonl"), "w", encoding="utf-8") as handle:
            for r in rows[:2]:
                handle.write(json.dumps(r) + "\n")
        with open(os.path.join(supply, "ledger.jsonl"), "w", encoding="utf-8") as handle:
            for r in rows[2:]:
                handle.write(json.dumps(r) + "\n")
        table = bt.cost_table(taste_dir=tmp)["sources"]
        self.assertEqual(table["github-search"]["requests"], 2)
        self.assertEqual(table["github-search"]["ledger_bytes"], 1250)
        self.assertEqual(table["github-search"]["total_bytes"], 1250)
        self.assertEqual(table["npm-search"]["requests"], 3)
        self.assertEqual(table["npm-search"]["ledger_bytes"], 110)
        self.assertEqual(table["github-search"]["tokens"], 0)
        self.assertEqual(table["github-search"]["cost_usd"], 0.0)
        self.assertEqual(table["github-search"]["human_minutes"], 0)
        # a source absent from every ledger and manifest has unknown cost, never 0
        self.assertTrue(bt.is_unknown(table["wordpress-themes"]))
        self.assertTrue(bt.is_unknown(table["t09-judge"]))

    def test_locked_cost_table_has_per_source_bytes_and_zero_tokens_cost_human(self):
        table = bt.cost_table()
        srcs = table["sources"]
        self.assertEqual(srcs["github-search"]["requests"], 3)
        self.assertEqual(srcs["github-search"]["ledger_bytes"], 16206)
        self.assertEqual(srcs["github-search"]["total_bytes"], 16206)
        self.assertEqual(srcs["npm-search"]["requests"], 3)
        self.assertEqual(srcs["npm-search"]["ledger_bytes"], 27589)
        self.assertEqual(srcs["wordpress-themes"]["requests"], 2)
        self.assertEqual(srcs["wordpress-themes"]["ledger_bytes"], 86118)
        self.assertEqual(srcs["chrome-status-timeline-508"]["total_bytes"], 375531)
        self.assertEqual(srcs["chrome-status-timeline-508"]["requests"], 0)
        for sid, c in srcs.items():
            if bt.is_unknown(c):
                continue
            self.assertEqual(c["tokens"], 0, sid)
            self.assertEqual(c["cost_usd"], 0.0, sid)
            self.assertEqual(c["human_minutes"], 0.0, sid)
        self.assertTrue(bt.is_unknown(srcs["t09-judge"]), "no ledger row and no manifest -> unknown cost, never 0")

    def test_frozen_sources_file_matches_recomputed_cost_table(self):
        frozen = json.load(open(SOURCES, encoding="utf-8"))
        self.assertEqual(frozen["schema"], bt.COSTS_SCHEMA)
        recomputed = bt.cost_table()
        for sid, value in frozen["sources"].items():
            self.assertEqual(recomputed["sources"][sid], value, sid)
        self.assertEqual(frozen["sources"]["github-search"]["tokens"], 0)
        self.assertEqual(frozen["sources"]["github-search"]["cost_usd"], 0.0)
        self.assertEqual(frozen["sources"]["github-search"]["human_minutes"], 0.0)

    def test_unknown_cost_source_with_zero_marginal_value_is_not_flagged_low_value(self):
        observations = base_series()
        preds = [pred("p1", "m", "2026-H1", "up", 0.9, sources=["src-a", "mystery"])]
        labels = [label("p1", "independent_blind", "up", source="src-a")]
        costs = {"src-a": {"requests": 1, "ledger_bytes": 10, "total_bytes": 10, "tokens": 0, "cost_usd": 0.0, "human_minutes": 0.0}}
        sv = bt.source_value(ledger(preds), observations, labels, "2026-06-02T00:00:00Z", costs=costs)
        rows = {r["source"]: r for r in sv["sources"]}
        self.assertTrue(rows["mystery"]["marginal_value"]["zero_marginal_value"])
        self.assertTrue(bt.is_unknown(rows["mystery"]["cost"]))
        self.assertFalse(rows["mystery"]["low_value"])
        self.assertEqual(rows["mystery"]["low_value_reason"], "cost_unknown")


# --- locked data and the supply-leads-differentiation hypothesis -------------------------------

class LockedDataTest(unittest.TestCase):
    def _locked(self, now=NOW):
        doc = bt.load_ledger(LEDGER)
        result = bt.run_backtest(doc, bt.load_observations(), bt.load_labels(), now)
        return doc, result, bt.decide(result)

    def test_locked_ledger_has_expected_prediction_kinds_and_counts(self):
        doc, result, decision = self._locked()
        self.assertGreaterEqual(len(doc["predictions"]), 8)
        c = result["counts"]
        self.assertEqual(c["total"], len(doc["predictions"]))
        self.assertEqual(c["due"], 7)
        self.assertEqual(c["labeled_real"], 4)
        self.assertEqual(c["labeled_real_independent_blind"], 0)
        self.assertEqual(c["labeled_real_observed_measurement"], 4)
        self.assertEqual(c["simulated_only"], 1)
        self.assertEqual(c["expired_no_label"], 1)
        self.assertEqual(c["unknown_no_label"], 3)
        self.assertEqual(c["not_due"], 3)
        self.assertEqual(c["scored"], 4)
        self.assertEqual(c["due"], c["labeled_real"] + c["unknown_no_label"])

    def test_locked_decision_is_insufficient_evidence_and_nothing_is_validated(self):
        doc, result, decision = self._locked()
        self.assertEqual(decision["decision"], "insufficient_evidence")
        self.assertFalse(decision["declared_valid"])
        self.assertFalse(decision["prediction_useful"])
        self.assertEqual(decision["validated"], [])
        self.assertEqual(decision["refuted"], [])
        self.assertIn("p-templating-leads-blind-2026-12", decision["simulated_only"])
        self.assertIn("p-templating-leads-blind-2026-12", decision["unknown_no_label"])
        self.assertEqual(decision["observed_measurement_scored"],
                         ["p-github-julnov-remeasure-2026", "p-github-julnov-remeasure-trend-2026",
                          "p-supply-npm-total-remeasure-2026-12-24", "p-supply-wp-template-copies-remeasure-2026-12-24"])
        self.assertTrue(any("D-INSUFFICIENT-NO-INDEPENDENT-BLIND" in r for r in decision["reasons"]))

    def test_locked_simulated_blind_prediction_is_never_scored_or_validated(self):
        doc, result, _ = self._locked()
        item = [r for r in result["predictions"] if r["id"] == "p-templating-leads-blind-2026-12"][0]
        self.assertEqual(item["status"], "simulated_only")
        self.assertFalse(item["scored"])
        self.assertEqual(item["label"]["label_kind"], "simulated_blind")
        self.assertTrue(item["label"]["simulated"])
        self.assertFalse(item["label"]["real_human"])
        self.assertNotIn("scores", item)
        # it is excluded from every aggregate and from calibration
        cal = bt.calibration(result)
        self.assertEqual(cal["n_scored"], 4)
        self.assertEqual(cal["by_kind"]["independent_blind"]["n"], 0)
        ids = [m for b in cal["bins"] for m in b["members"]]
        self.assertNotIn("p-templating-leads-blind-2026-12", ids)

    def test_locked_brier_baselines_calibration_and_coverage(self):
        doc, result, decision = self._locked()
        agg = result["aggregates"]["all_scored"]
        # 3 constant pragnoses p .8/.75/.7 on y=1 -> brier .04/.0625/.09; 1 trend p .6 on y=0 -> .36
        # mean = (0.04 + 0.0625 + 0.09 + 0.36) / 4 = 0.5525 / 4 = 0.138125
        self.assertAlmostEqual(agg["prediction"]["brier"], 0.138125, places=6)
        self.assertEqual(agg["constant"]["brier"], 0.0)
        self.assertEqual(agg["constant"]["n"], 4)
        self.assertEqual(agg["trend_extrapolation"]["n"], 2)
        self.assertAlmostEqual(agg["trend_extrapolation"]["brier"], 1.0, places=6)
        self.assertEqual(agg["paired"]["n"], 2)
        self.assertAlmostEqual(agg["paired"]["prediction"], 0.2, places=6)
        self.assertEqual(agg["paired"]["constant"], 0.0)
        self.assertAlmostEqual(agg["paired"]["trend_extrapolation"], 1.0, places=6)
        self.assertEqual(agg["useful"], 0)
        cal = bt.calibration(result)
        self.assertTrue(cal["small_n"])
        self.assertAlmostEqual(cal["ece"], 0.3375, places=6)
        self.assertAlmostEqual(cal["mce"], 0.6, places=6)
        self.assertAlmostEqual(cal["brier_decomposition"]["sum_check"], cal["brier"], places=6)
        cov = result["coverage"]
        self.assertAlmostEqual(cov["usable_label_coverage"], 4 / 7.0, places=6)
        self.assertEqual(cov["real_independent_blind_coverage"], 0.0)

    def test_locked_remeasured_prediction_reads_the_real_t03_demo_outcome(self):
        doc, result, _ = self._locked()
        item = [r for r in result["predictions"] if r["id"] == "p-github-julnov-remeasure-2026"][0]
        self.assertEqual(item["status"], "scored")
        self.assertEqual(item["reference"]["observation_id"], "obs-github-julnov-2026-t02")
        self.assertEqual(item["reference"]["value"], 4709.0)
        # at issued_at 2026-12-24T00:00:00Z only T02 was collected; the T03 demo at 10:05:51Z is the outcome
        self.assertEqual(item["outcome"]["observation_id"], "obs-github-julnov-2026-t03demo")
        self.assertEqual(item["outcome"]["value"], 4708.0)
        self.assertEqual(item["outcome"]["realized_direction"], "flat")
        self.assertEqual(item["outcome"]["y"], 1)
        self.assertEqual(item["label"]["label_kind"], "observed_measurement")
        # trend extrapolation at issued_at: (4709-2010)/2010 = +134.28% -> 11032.18, up
        te = item["baselines"]["trend_extrapolation"]
        self.assertEqual(te["direction"], "up")
        self.assertAlmostEqual(te["last_step_pct"], 134.278607, places=5)
        self.assertAlmostEqual(te["value"], 11032.179602, places=4)
        self.assertFalse(item["scores"]["useful"])

    def test_locked_sources_marginal_value_and_low_value(self):
        doc = bt.load_ledger(LEDGER)
        observations = bt.load_observations()
        labels = bt.load_labels()
        sv = bt.source_value(doc, observations, labels, NOW, costs=bt.load_costs())
        rows = {r["source"]: r for r in sv["sources"]}
        # github-search, npm-search, wordpress-themes carry real labeled predictions -> marginal value
        for sid in ("github-search", "npm-search", "wordpress-themes"):
            mv = rows[sid]["marginal_value"]
            self.assertFalse(mv["zero_marginal_value"], sid)
            self.assertTrue(mv["scored_lost"], sid)
            self.assertFalse(rows[sid]["low_value"], sid)
            self.assertIsInstance(rows[sid]["cost"], dict, sid)
            self.assertEqual(rows[sid]["cost"]["tokens"], 0)
            self.assertEqual(rows[sid]["cost"]["cost_usd"], 0.0)
            self.assertEqual(rows[sid]["cost"]["human_minutes"], 0.0)
        self.assertAlmostEqual(rows["npm-search"]["marginal_value"]["brier_delta_if_removed"], 0.025208, places=6)
        self.assertAlmostEqual(rows["wordpress-themes"]["marginal_value"]["brier_delta_if_removed"], 0.016042, places=6)
        # chrome sources only feed not-due 2027 predictions today: zero marginal value, positive locked
        # snapshot bytes -> low_value
        for sid in ("chrome-status-timeline-508", "chrome-csspopularity"):
            self.assertTrue(rows[sid]["marginal_value"]["zero_marginal_value"], sid)
            self.assertTrue(rows[sid]["used_only_by_not_due"], sid)
            self.assertTrue(rows[sid]["low_value"], sid)
            self.assertEqual(rows[sid]["low_value_reason"], "zero marginal value with positive cost")
            self.assertGreater(rows[sid]["cost"]["total_bytes"], 0)
        self.assertEqual(sv["low_value_sources"], ["chrome-csspopularity", "chrome-status-timeline-508"])
        # t09-judge: only a simulated_blind prediction and a not-due one; cost unknown -> not flagged
        self.assertTrue(rows["t09-judge"]["marginal_value"]["zero_marginal_value"])
        self.assertEqual(rows["t09-judge"]["marginal_value"]["simulated_only_lost"], 1)
        self.assertTrue(bt.is_unknown(rows["t09-judge"]["cost"]))
        self.assertFalse(rows["t09-judge"]["low_value"])
        self.assertEqual(rows["t09-judge"]["low_value_reason"], "cost_unknown")

    def test_supply_leads_differentiation_prediction_present_with_due_and_falsification(self):
        doc = json.load(open(LEDGER, encoding="utf-8"))
        matches = [p for p in doc["predictions"] if p["id"] == "p-supply-leads-differentiation-2027"]
        self.assertEqual(len(matches), 1)
        p = matches[0]
        self.assertEqual(p["issued_at"], "2026-12-24T15:00:00Z")
        self.assertEqual(p["due_at"], "2027-06-30T23:59:59Z")
        self.assertEqual(p["audience"], "public_web")
        self.assertEqual(p["metric"], "differentiation_or_recognition_drop")
        self.assertEqual(p["direction"], "up")
        self.assertEqual(p["method"], "trend")
        self.assertEqual(p["label_source"], "independent_blind")
        self.assertIn("template supply", p["hypothesis"].lower())
        self.assertIn("npm", p["hypothesis"].lower())
        self.assertIn("wordpress", p["hypothesis"].lower())
        self.assertIn("falsification", p)
        self.assertIn("2027-06-30", p["falsification"])
        self.assertIn("independent blind", p["falsification"].lower())
        self.assertIn("unknown", p["falsification"].lower())
        self.assertIn("npm-search", p["sources"])
        self.assertIn("wordpress-themes", p["sources"])
        # not due at NOW and has no label
        _, result, decision = self._locked()
        item = [r for r in result["predictions"] if r["id"] == p["id"]][0]
        self.assertEqual(item["status"], "not_due")
        self.assertIn(p["id"], decision["not_due"])
        self.assertTrue(bt.is_unknown(item["outcome"]))
        # the T04 supply observations backing it are real and on main
        obs = {o["id"]: o for o in bt.load_observations()["observations"]}
        self.assertEqual(obs["obs-t04-npm-search-total"]["value"], 1444)
        self.assertFalse(obs["obs-t04-npm-search-total"]["simulated"])
        self.assertEqual(obs["obs-t04-wordpress-template-copies"]["value"], 10)
        self.assertFalse(obs["obs-t04-wordpress-template-copies"]["simulated"])


# --- determinism, offline, CLI -----------------------------------------------------------------

class DeterminismOfflineCliTest(unittest.TestCase):
    def test_two_runs_are_identical_and_hash_seed_independent(self):
        doc = bt.load_ledger(LEDGER)
        observations = bt.load_observations()
        labels = bt.load_labels()
        r1 = bt.run_backtest(doc, observations, labels, NOW)
        r2 = bt.run_backtest(doc, observations, labels, NOW)
        self.assertEqual(json.dumps(r1, sort_keys=True), json.dumps(r2, sort_keys=True))
        self.assertEqual(r1["result_digest"], r2["result_digest"])
        outputs = []
        for seed in ("0", "1", "12345"):
            env = dict(os.environ)
            env["PYTHONHASHSEED"] = seed
            env["PYTHONDONTWRITEBYTECODE"] = "1"
            proc = subprocess.run([sys.executable, "-B", SCRIPT, "report", "--now", NOW, "--json"],
                                  capture_output=True, text=True, env=env)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            outputs.append(proc.stdout)
        self.assertEqual(outputs[0], outputs[1])
        self.assertEqual(outputs[1], outputs[2])
        report = json.loads(outputs[0])
        self.assertEqual(report["result"]["result_digest"], r1["result_digest"])
        self.assertEqual(report["decision"]["decision"], "insufficient_evidence")

    def test_no_network_or_model_client_imports(self):
        forbidden = {"urllib", "socket", "http", "requests", "httpx", "ssl", "ftplib", "smtplib",
                     "openai", "anthropic", "transformers"}
        for name in ("backtest.py",):
            tree = ast.parse(open(os.path.join(BACKTEST, name), encoding="utf-8").read())
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        self.assertNotIn(alias.name.split(".")[0], forbidden, name)
                elif isinstance(node, ast.ImportFrom) and node.module:
                    self.assertNotIn(node.module.split(".")[0], forbidden, name)
        # the test file imports urllib.request/socket only to monkeypatch them and prove no call is made;
        # the dynamic check below asserts that no call was attempted
        test_src = open(os.path.abspath(__file__), encoding="utf-8").read()
        self.assertNotIn("requests." + "get(", test_src)
        self.assertNotIn("urllib.request." + "urlretrieve(", test_src)

    def test_backtest_makes_no_network_calls(self):
        calls = []
        orig_socket = socket.socket
        orig_urlopen = urllib.request.urlopen

        def fail_socket(*args, **kwargs):
            calls.append("socket")
            raise AssertionError("network call attempted: socket")

        def fail_urlopen(*args, **kwargs):
            calls.append("urllib")
            raise AssertionError("network call attempted: urlopen")

        socket.socket = fail_socket
        urllib.request.urlopen = fail_urlopen
        try:
            doc = bt.load_ledger(LEDGER)
            result = bt.run_backtest(doc, bt.load_observations(), bt.load_labels(), NOW)
            bt.calibration(result)
            bt.decide(result)
            bt.source_value(doc, bt.load_observations(), bt.load_labels(), NOW, costs=bt.load_costs())
            bt.cost_table()
        finally:
            socket.socket = orig_socket
            urllib.request.urlopen = orig_urlopen
        self.assertEqual(calls, [])

    def test_cli_run_calibration_sources_report_and_lookahead_exit_codes(self):
        env = dict(os.environ)
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "run", "--now", NOW], capture_output=True, text=True, env=env)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        last = proc.stdout.strip().splitlines()[-1]
        self.assertEqual(last, "taste-backtest-ok tests=0/0 predictions=10 due=7 labeled=4 unknown=3 not_due=3 brier=0.1381 decision=insufficient_evidence")
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "calibration", "--now", NOW, "--json"], capture_output=True, text=True, env=env)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        cal = json.loads(proc.stdout)
        self.assertEqual(cal["n_scored"], 4)
        self.assertAlmostEqual(cal["ece"], 0.3375, places=6)
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "sources", "--now", NOW, "--json"], capture_output=True, text=True, env=env)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        sv = json.loads(proc.stdout)
        self.assertEqual(sv["low_value_sources"], ["chrome-csspopularity", "chrome-status-timeline-508"])
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "report", "--now", NOW], capture_output=True, text=True, env=env)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("decision=insufficient_evidence", proc.stdout)
        self.assertTrue(proc.stdout.strip().splitlines()[-1].startswith("taste-backtest-ok "))
        # a lookahead document is refused by the CLI with a non-zero exit and the named code
        tmp = tempfile.mkdtemp(prefix="taste-t12-cli-")
        self.addCleanup(shutil.rmtree, tmp, True)
        observations = bt.load_observations()["observations"]
        for o in observations:
            if o["id"] == "obs-github-julnov-2026-t02":
                # collected later than p-github-julnov-remeasure-2026's issued_at 2026-12-24T00:00:00Z
                o["collected_at"] = "2026-12-25T00:00:00Z"
        obs_path = os.path.join(tmp, "observations.json")
        with open(obs_path, "w", encoding="utf-8") as handle:
            json.dump({"schema": bt.OBSERVATIONS_SCHEMA, "observations": observations}, handle)
        proc = subprocess.run([sys.executable, "-B", SCRIPT, "run", "--ledger", LEDGER, "--observations", obs_path,
                               "--labels", LABELS, "--now", NOW], capture_output=True, text=True, env=env)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("not ok - lookahead_refused", proc.stdout)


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
    print("taste backtest tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
