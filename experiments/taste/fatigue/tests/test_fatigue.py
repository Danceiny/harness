#!/usr/bin/env python3
"""Tests for Taste RSI T05 (#145): HN comment fatigue signals and unrelated-negativity exclusion.

Offline only: replay and classification never touch the network, a model or the wall clock; the
model pass is exercised with an injected stub; the locked snapshot is read from disk only.

Run: python3 -B experiments/taste/fatigue/tests/test_fatigue.py
Prints `ok - <name>` lines and a final `taste fatigue tests: N/N passed` summary.
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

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
FATIGUE = os.path.dirname(HERE)
TASTE = os.path.dirname(FATIGUE)
sys.path.insert(0, FATIGUE)
sys.path.insert(0, TASTE)

import calibration  # noqa: E402
import classify  # noqa: E402
import fetch  # noqa: E402
import records  # noqa: E402
import replay  # noqa: E402
import taste  # noqa: E402

SNAPSHOT = os.path.join(FATIGUE, "snapshots", "2026-12-23")
LABELS = os.path.join(FATIGUE, "holdout", "labels.json")
REF_49044238 = (
    "The funny thing is that there\u2019s a relatively high amount of hype this year around iOS and macOS being a "
    "stability and performance release with very few features, on purpose.<p>I just can\u2019t agree with you that "
    "this software is anywhere near the kind of misery you\u2019re describing.<p>To head this off at the pass, I\u2019m "
    "not even a macOS user\u2026I switched off to Linux last year. I also didn\u2019t like Liquid Glass and oddly I got "
    "tired of the notch more than anything. I also just needed more storage in my computer."
)
REF_49044499 = (
    "I agree with you but I think it&#x27;s worth pointing out that this is a new occurrence.<p>It&#x27;s not just the "
    "performance of software but the UI and features themselves. The constant UI redesigns leave legacy users "
    "disoriented. It seems like they often just change things for the sake of changing things."
)
REF_47807730 = (
    "We can skip Web3... Web 4.0 is twilight gradients, glassmorphism, text size xs in tailwind, and cards and pills "
    "for every UI component. Along with self-explanatory help text acting as filler under every header."
)
REF_45690934 = "I like the glassmorphism of the pill-shaped FAB on your site."


def ref_item(cid, text, author="someone", created_at="2026-01-01T00:00:00.000Z"):
    return {"comment_id": cid, "text": text, "author": author, "created_at": created_at}


class RuleClassificationTest(unittest.TestCase):
    def test_49044238_notch_tiredness_is_not_liquid_glass_fatigue(self):
        rec = classify.classify_comment(ref_item("49044238", REF_49044238))
        self.assertFalse(rec["ambiguous"])
        self.assertEqual(rec["object"], "notch")
        self.assertEqual(rec["cause"], "unrelated")
        self.assertEqual(rec["attitude"], "negative")
        self.assertEqual(rec["rule"], "R-NOTCH")
        self.assertNotIn("glassmorphism", rec["objects"])
        self.assertIn("not_fatigue", rec["labels"])
        self.assertIn("not_about_liquid_glass", rec["labels"])
        self.assertNotEqual(rec["object"], "liquid-glass")
        self.assertNotEqual(rec["object"], "glassmorphism")
        self.assertEqual(rec["evidence_span"]["quote"], "tired of the notch")
        plain = classify.plain_text(REF_49044238)
        span = rec["evidence_span"]
        self.assertEqual(plain[span["start"]:span["end"]], span["quote"])

    def test_49044499_redesign_disorientation_is_not_glassmorphism_fatigue(self):
        rec = classify.classify_comment(ref_item("49044499", REF_49044499))
        self.assertFalse(rec["ambiguous"])
        self.assertEqual(rec["object"], "redesign")
        self.assertEqual(rec["cause"], "unrelated")
        self.assertEqual(rec["rule"], "R-REDESIGN-DISORIENT")
        self.assertIn("not_about_glassmorphism", rec["labels"])
        self.assertIn("not_fatigue", rec["labels"])
        self.assertEqual(rec["evidence_span"]["quote"], "constant UI redesigns")

    def test_47807730_template_sameness_not_pure_fatigue(self):
        rec = classify.classify_comment(ref_item("47807730", REF_47807730))
        self.assertFalse(rec["ambiguous"])
        self.assertEqual(rec["object"], "glassmorphism")
        self.assertEqual(rec["attitude"], "negative")
        self.assertEqual(rec["cause"], "template_sameness")
        self.assertEqual(rec["rule"], "R-TEMPLATE-CLICHE")
        self.assertIn("not_necessarily_fatigue", rec["labels"])
        self.assertNotEqual(rec["cause"], "fatigue")
        quote = rec["evidence_span"]["quote"]
        self.assertIn("cards and pills for every UI component", quote)
        plain = classify.plain_text(REF_47807730)
        span = rec["evidence_span"]
        self.assertEqual(plain[span["start"]:span["end"]], quote)

    def test_45690934_positive_preference_not_fatigue(self):
        rec = classify.classify_comment(ref_item("45690934", REF_45690934))
        self.assertFalse(rec["ambiguous"])
        self.assertEqual(rec["object"], "glassmorphism")
        self.assertEqual(rec["attitude"], "positive")
        self.assertEqual(rec["cause"], "preference")
        self.assertEqual(rec["rule"], "R-PREFERENCE-LIKE")
        self.assertIn("not_fatigue", rec["labels"])
        self.assertIn("I like the glassmorphism of the pill-shaped FAB", rec["evidence_span"]["quote"])

    def test_47807730_and_45690934_keep_different_causes_and_contexts(self):
        a = classify.classify_comment(ref_item("47807730", REF_47807730))
        b = classify.classify_comment(ref_item("45690934", REF_45690934))
        self.assertEqual(a["object"], b["object"])
        self.assertNotEqual(a["cause"], b["cause"])
        self.assertNotEqual(a["attitude"], b["attitude"])
        self.assertNotEqual(a["rule"], b["rule"])
        self.assertNotEqual(a["evidence_span"]["quote"], b["evidence_span"]["quote"])

    def test_each_cause_class_has_a_synthetic_rule_case(self):
        cases = [
            ("I'm so tired of glassmorphism everywhere. Every landing page looks the same.", "fatigue", "glassmorphism", "R-FATIGUE-TIRED"),
            ("I'm sick of liquid glass already; every app on my iPhone uses it.", "fatigue", "liquid-glass", "R-FATIGUE-TIRED"),
            ("Another SaaS landing page with glassmorphism, gradient blobs and cards and pills for every component. It's a template cliché.", "template_sameness", "glassmorphism", "R-TEMPLATE-CLICHE"),
            ("Glassmorphism cards with heavy backdrop blur make the page slow and drain the battery on older phones.", "performance", "glassmorphism", "R-PERF"),
            ("The translucent glass panels have low contrast and the text is hard to read against busy backgrounds.", "readability", "glassmorphism", "R-READABILITY"),
            ("I miss the old flat design; the classic look used to be cleaner and simpler. Bring back the old style.", "nostalgia", "other", "R-NOSTALGIA"),
            ("I really love the glassmorphism effect on the new dashboard; it looks great.", "preference", "glassmorphism", "R-PREFERENCE-LIKE"),
            ("The subscription pricing is too expensive and the App Store fees are absurd.", "unrelated", "other", "R-UNRELATED"),
            ("I got tired of the notch on my MacBook more than anything.", "unrelated", "notch", "R-NOTCH"),
            ("The constant UI redesigns leave long-time users disoriented.", "unrelated", "redesign", "R-REDESIGN-DISORIENT"),
        ]
        for text, cause, obj, rule in cases:
            rec = classify.classify_comment({"comment_id": "syn", "text": text})
            self.assertFalse(rec["ambiguous"], text)
            self.assertEqual(rec["cause"], cause, text)
            self.assertEqual(rec["object"], obj, text)
            self.assertEqual(rec["rule"], rule, text)
            span = rec["evidence_span"]
            self.assertEqual(text[span["start"]:span["end"]], span["quote"])
            self.assertEqual(rec["output_kind"], "线索")
            self.assertFalse(rec["calibrated"])

    def test_liquid_glass_is_never_folded_into_glassmorphism(self):
        rec = classify.classify_comment({"comment_id": "x", "text": "I'm sick of liquid glass already; every app uses it."})
        self.assertEqual(rec["object"], "liquid-glass")
        self.assertNotEqual(rec["object"], "glassmorphism")
        rec2 = classify.classify_comment({"comment_id": "y", "text": "I'm tired of glassmorphism everywhere."})
        self.assertEqual(rec2["object"], "glassmorphism")
        self.assertEqual(classify.detect_objects("liquid glass and glassmorphism"), ["glassmorphism", "liquid-glass"])

    def test_ambiguous_items_are_flagged_unknown_and_never_a_verdict(self):
        for text in [
            "It's glassy and shiny, but I don't know, maybe it works for some apps and not others; hard to say.",
            "I don't hate glassmorphism, but I wouldn't miss it either.",
            "Glassmorphism is not my favorite, but it looks fine on small cards.",
            "The weather today is sunny and warm.",
        ]:
            rec = classify.classify_comment({"comment_id": "amb", "text": text})
            self.assertTrue(rec["ambiguous"], text)
            self.assertEqual(rec["cause"], "unknown")
            self.assertEqual(rec["method"], "rule")
            self.assertIn("ambiguous", rec["labels"])
            self.assertEqual(rec["output_kind"], "线索")
            self.assertFalse(rec["calibrated"])
            self.assertTrue(rec["ambiguous_reason"])

    def test_plain_text_decodes_hn_html_and_keeps_offsets(self):
        text = "A &amp; B<p>Second &#x27;part&#x27;"
        plain = classify.plain_text(text)
        self.assertEqual(plain, "A & B\n\nSecond 'part'")
        rec = classify.classify_comment({"comment_id": "z", "text": "I like the glassmorphism card<p>Second part"})
        span = rec["evidence_span"]
        full = classify.plain_text("I like the glassmorphism card<p>Second part")
        self.assertEqual(full[span["start"]:span["end"]], span["quote"])

    def test_evidence_span_offsets_are_char_offsets_into_plain_text(self):
        for text in (REF_49044238, REF_49044499, REF_47807730, REF_45690934):
            rec = classify.classify_comment({"comment_id": "c", "text": text})
            plain = classify.plain_text(text)
            span = rec["evidence_span"]
            self.assertGreaterEqual(span["start"], 0)
            self.assertGreater(span["end"], span["start"])
            self.assertEqual(plain[span["start"]:span["end"]], span["quote"])


class ModelPassTest(unittest.TestCase):
    CAPS = {"per_call_max_tokens": 200, "per_call_max_cost_usd": 0.01,
            "per_run_max_tokens": 1000, "per_run_max_cost_usd": 0.05}

    def _stub(self, cause="template_sameness"):
        calls = []

        def model_fn(payload):
            calls.append(payload)
            return {"cause": cause, "object": "glassmorphism", "attitude": "negative",
                    "evidence_span": {"start": 0, "end": 4},
                    "usage": {"tokens": 120, "cost_usd": 0.002}}
        return model_fn, calls

    def test_model_pass_refused_without_declared_caps(self):
        item = {"comment_id": "amb", "text": "It's glassy and shiny, maybe it works for some apps."}
        model_fn, calls = self._stub()
        for caps in (None, {}, {"per_call_max_tokens": 100}, {"per_call_max_tokens": None, "per_call_max_cost_usd": 0.01,
                                                             "per_run_max_tokens": 100, "per_run_max_cost_usd": 0.1}):
            with self.assertRaises(classify.CapsError) as caught:
                classify.classify_with_model(item, model_fn, caps)
            self.assertIn(caught.exception.code, ("caps_not_declared", "invalid_caps"))
        self.assertEqual(calls, [])

    def test_model_stub_called_only_for_ambiguous_samples(self):
        ambiguous = {"comment_id": "amb", "text": "It's glassy and shiny, maybe it works for some apps."}
        settled = ref_item("45690934", REF_45690934)
        model_fn, calls = self._stub("template_sameness")
        usage = {"calls": 0, "tokens": 0, "cost_usd": 0.0, "per_call": []}
        seen = set()
        out_settled = classify.classify_with_model(settled, model_fn, self.CAPS, usage=usage, seen=seen)
        self.assertFalse(out_settled["model_called"])
        self.assertEqual(out_settled["reason"], "not_ambiguous")
        self.assertEqual(calls, [])
        self.assertEqual(usage["calls"], 0)

        out_amb = classify.classify_with_model(ambiguous, model_fn, self.CAPS, usage=usage, seen=seen)
        self.assertTrue(out_amb["model_called"])
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]["comment_id"], "amb")
        self.assertEqual(out_amb["record"]["method"], "model")
        self.assertEqual(out_amb["record"]["cause"], "template_sameness")
        self.assertEqual(out_amb["record"]["output_kind"], "线索")
        self.assertFalse(out_amb["record"]["calibrated"])
        self.assertEqual(usage["calls"], 1)
        self.assertEqual(usage["tokens"], 120)
        self.assertAlmostEqual(usage["cost_usd"], 0.002)
        self.assertEqual(usage["per_call"], [{"comment_id": "amb", "tokens": 120, "cost_usd": 0.002}])

    def test_duplicate_item_is_not_paid_twice(self):
        ambiguous = {"comment_id": "amb", "text": "It's glassy and shiny, maybe it works for some apps."}
        model_fn, calls = self._stub()
        usage = {"calls": 0, "tokens": 0, "cost_usd": 0.0, "per_call": []}
        seen = set()
        first = classify.classify_with_model(ambiguous, model_fn, self.CAPS, usage=usage, seen=seen)
        second = classify.classify_with_model(ambiguous, model_fn, self.CAPS, usage=usage, seen=seen)
        self.assertTrue(first["model_called"])
        self.assertFalse(second["model_called"])
        self.assertEqual(second["reason"], "duplicate_item")
        self.assertEqual(len(calls), 1)
        self.assertEqual(usage["calls"], 1)

    def test_per_call_and_per_run_caps_are_enforced(self):
        ambiguous = {"comment_id": "amb", "text": "It's glassy and shiny, maybe it works for some apps."}
        # per-call token cap exceeded -> refused before commit
        def big(payload):
            return {"cause": "fatigue", "object": "glassmorphism", "attitude": "negative",
                    "evidence_span": {"start": 0, "end": 4}, "usage": {"tokens": 500, "cost_usd": 0.001}}
        with self.assertRaises(classify.CapsError) as caught:
            classify.classify_with_model(ambiguous, big, self.CAPS)
        self.assertEqual(caught.exception.code, "per_call_token_cap_exceeded")
        # per-run token cap: first call fits, second is refused
        caps = dict(self.CAPS, per_call_max_tokens=150, per_run_max_tokens=150)
        model_fn, calls = self._stub()
        usage = {"calls": 0, "tokens": 0, "cost_usd": 0.0, "per_call": []}
        seen = set()
        first = classify.classify_with_model({"comment_id": "a", "text": "It's glassy, maybe."}, model_fn, caps, usage=usage, seen=seen)
        second = classify.classify_with_model({"comment_id": "b", "text": "It's shiny, maybe."}, model_fn, caps, usage=usage, seen=seen)
        self.assertTrue(first["model_called"])
        self.assertFalse(second["model_called"])
        self.assertTrue(second["reason"].startswith("run_token_cap"))
        self.assertEqual(usage["calls"], 1)

    def test_usage_must_be_reported_truthfully(self):
        ambiguous = {"comment_id": "amb", "text": "It's glassy and shiny, maybe it works for some apps."}
        def liar(payload):
            return {"cause": "fatigue", "object": "glassmorphism", "attitude": "negative",
                    "evidence_span": {"start": 0, "end": 4}, "usage": {"tokens": -1, "cost_usd": 0.0}}
        with self.assertRaises(classify.CapsError) as caught:
            classify.classify_with_model(ambiguous, liar, self.CAPS)
        self.assertEqual(caught.exception.code, "invalid_usage")

    def test_classify_module_never_imports_network_or_calls_a_live_model(self):
        source = open(os.path.join(FATIGUE, "classify.py"), encoding="utf-8").read()
        for banned in ("urllib", "http.client", "socket", "requests", "openai", "anthropic"):
            self.assertNotIn("import " + banned, source)
            self.assertNotIn("from " + banned, source)


class HoldoutMetricsTest(unittest.TestCase):
    def _tiny_doc(self):
        def item(iid, a, b, a_abstain=False, b_abstain=False):
            return {
                "id": iid, "comment_id": iid, "text": "irrelevant",
                "annotators": {
                    "a": {"abstain": a_abstain, "labels": a, "real_human": False},
                    "b": {"abstain": b_abstain, "labels": b, "real_human": False},
                },
            }
        return {
            "real_human_labels": False,
            "items": [
                item("i1", {"cause": "fatigue"}, {"cause": "fatigue"}),
                item("i2", {"cause": "fatigue"}, {"cause": "fatigue"}),
                item("i3", {"cause": "preference"}, {"cause": "preference"}),
                item("i4", {"cause": "preference"}, {"cause": "fatigue"}),  # disagreement -> excluded from gold
                item("i5", {"cause": "unrelated"}, {"cause": "unrelated"}),
                item("i6", None, {"cause": "fatigue"}, a_abstain=True),  # one abstain -> uses b
                item("i7", None, None, a_abstain=True, b_abstain=True),  # both abstain -> gold abstain
            ],
        }

    def test_precision_recall_agreement_and_abstentions_on_tiny_fixture(self):
        doc = self._tiny_doc()
        # predictions: i1 fatigue (tp), i2 template_sameness (fn fatigue + fp template), i3 preference (tp),
        # i4 (disagreement, ignored), i5 ambiguous -> abstain, i6 fatigue (tp), i7 ambiguous -> abstain
        preds = {
            "i1": {"ambiguous": False, "cause": "fatigue", "rule": "R1"},
            "i2": {"ambiguous": False, "cause": "template_sameness", "rule": "R2"},
            "i3": {"ambiguous": False, "cause": "preference", "rule": "R3"},
            "i4": {"ambiguous": False, "cause": "preference", "rule": "R3"},
            "i5": {"ambiguous": True, "cause": "unknown", "rule": None},
            "i6": {"ambiguous": False, "cause": "fatigue", "rule": "R1"},
            "i7": {"ambiguous": True, "cause": "unknown", "rule": None},
        }
        report = calibration.evaluate(doc, classifier=lambda item: preds[item["comment_id"]])
        self.assertEqual(report["n_items"], 7)
        # evaluable = agree/one_abstain items: i1,i2,i3,i5,i6 = 5 (i4 disagree, i7 both abstain)
        self.assertEqual(report["n_gold_evaluable"], 5)
        # fatigue: tp = i1, i6; fn = i2; fp = 0 -> precision 1.0, recall 2/3
        self.assertEqual(report["fatigue"]["tp"], 2)
        self.assertEqual(report["fatigue"]["fn"], 1)
        self.assertEqual(report["fatigue"]["fp"], 0)
        self.assertAlmostEqual(report["fatigue"]["precision"], 1.0)
        self.assertAlmostEqual(report["fatigue"]["recall"], 2 / 3.0, places=5)
        # template_sameness: fp = i2, fn = 0
        self.assertEqual(report["metrics"]["template_sameness"]["fp"], 1)
        self.assertEqual(report["metrics"]["template_sameness"]["fn"], 0)
        # agreement between A and B on cause: pairs where both labeled: i1..i5 -> 4 agree of 5
        self.assertEqual(report["agreement"]["n"], 5)
        self.assertAlmostEqual(report["agreement"]["raw_agreement"], 0.8)
        # kappa: po=0.8; pa: fatigue 0.4, preference 0.4, unrelated 0.2; pb: fatigue 0.6, preference 0.2, unrelated 0.2
        # expected = .4*.6 + .4*.2 + .2*.2 = .24+.08+.04 = .36; kappa = (.8-.36)/(1-.36) = .6875
        self.assertAlmostEqual(report["agreement"]["kappa"], 0.6875, places=4)
        self.assertEqual(report["annotator_abstentions"], {"a": 2, "b": 1})
        self.assertEqual(report["classifier_abstentions"], 2)
        self.assertEqual(len(report["gold_disagreements"]), 1)
        self.assertEqual(report["gold_disagreements"][0]["id"], "i4")
        # no real human labels -> never calibrated, output is a lead
        self.assertFalse(report["calibrated"])
        self.assertEqual(report["output_kind"], "线索")
        self.assertIn("labels_are_simulated_not_real_human", report["calibration_reasons"])

    def test_simulated_labels_never_calibrate_even_when_mmi_is_met(self):
        doc = {
            "real_human_labels": False,
            "items": [
                {"id": "a", "comment_id": "a", "text": "x",
                 "annotators": {"a": {"abstain": False, "labels": {"cause": "fatigue"}},
                                "b": {"abstain": False, "labels": {"cause": "fatigue"}}}},
            ],
        }
        report = calibration.evaluate(doc, classifier=lambda item: {"ambiguous": False, "cause": "fatigue", "rule": "R"})
        self.assertTrue(report["mmi"]["meets_mmi"])
        self.assertFalse(report["calibrated"])
        self.assertEqual(report["output_kind"], "线索")
        # a real human holdout with the same numbers would be calibrated
        doc["real_human_labels"] = True
        report2 = calibration.evaluate(doc, classifier=lambda item: {"ambiguous": False, "cause": "fatigue", "rule": "R"})
        self.assertTrue(report2["calibrated"])
        self.assertEqual(report2["output_kind"], "校准后的疲劳信号")

    def test_real_holdout_file_is_simulated_and_uncalibrated(self):
        doc = json.load(open(LABELS, encoding="utf-8"))
        self.assertFalse(doc["real_human_labels"])
        for labeler in doc["labelers"].values():
            self.assertTrue(labeler["simulated"])
            self.assertFalse(labeler["real_human"])
        for item in doc["items"]:
            for who in ("a", "b"):
                self.assertFalse(item["annotators"][who]["real_human"])
        report = calibration.evaluate(doc)
        self.assertFalse(report["calibrated"])
        self.assertEqual(report["output_kind"], "线索")
        self.assertGreater(report["n_items"], 10)
        self.assertGreater(report["annotator_abstentions"]["a"], 0)
        self.assertGreater(len(report["gold_disagreements"]), 0)
        # both real HN items and synthetic items are present
        self.assertTrue(any(i["synthetic"] for i in doc["items"]))
        self.assertTrue(any(not i["synthetic"] for i in doc["items"]))


class LockedSnapshotReplayTest(unittest.TestCase):
    def test_locked_snapshot_manifest_and_raw_digests_hold(self):
        loaded = records.load_locked(SNAPSHOT)
        manifest = loaded["manifest"]
        self.assertEqual(manifest["schema"], "harness.taste.hn-manifest/v1")
        self.assertEqual(manifest["protocol_sha256"], taste.protocol_sha256())
        self.assertGreaterEqual(len(manifest["entries"]), 12)
        for entry in manifest["entries"]:
            self.assertEqual(entry["http_status"], 200)
            self.assertEqual(len(entry["sha256"]), 64)
        ids = {e["id"] for e in manifest["entries"]}
        for needed in ("item-49044238", "item-47807730", "item-45690934", "search-2024", "search-2025", "search-2026"):
            self.assertIn(needed, ids)

    def test_replay_references_pass_the_three_acceptances(self):
        report = replay.replay(SNAPSHOT)
        self.assertTrue(report["ok"], [c for c in report["acceptance"] if not c["ok"]])
        by_name = {c["name"]: c for c in report["acceptance"]}
        for name in ("acceptance_1_notch_fatigue_is_not_liquid_glass_fatigue",
                     "acceptance_1b_child_redesign_disorientation_is_not_glass_fatigue",
                     "acceptance_2_47807730_and_45690934_keep_different_contexts",
                     "acceptance_3_non_exhaustive_43_49_are_leads_not_growth"):
            self.assertIn(name, by_name)
            self.assertTrue(by_name[name]["ok"], name)
        refs = report["references"]
        self.assertEqual(refs["49044238"]["object"], "notch")
        self.assertEqual(refs["49044238"]["cause"], "unrelated")
        self.assertNotIn("liquid-glass", [refs["49044238"]["object"]])
        self.assertEqual(refs["49044499"]["object"], "redesign")
        self.assertEqual(refs["47807730"]["cause"], "template_sameness")
        self.assertEqual(refs["47807730"]["attitude"], "negative")
        self.assertEqual(refs["45690934"]["cause"], "preference")
        self.assertEqual(refs["45690934"]["attitude"], "positive")
        # evidence spans are exact slices of the plain text
        raw = records.load_locked(SNAPSHOT)["raw"]
        item = json.loads(raw["item-49044238"].decode("utf-8"))
        plain = classify.plain_text(item["text"])
        span = refs["49044238"]["evidence_span"]
        self.assertEqual(plain[span["start"]:span["end"]], span["quote"])
        self.assertEqual(span["quote"], "tired of the notch")

    def test_replay_is_offline_no_sockets_no_urlopen(self):
        real_socket = socket.socket
        real_urlopen = urllib.request.urlopen

        def forbidden(*args, **kwargs):
            raise AssertionError("network access during offline replay")

        socket.socket = forbidden
        urllib.request.urlopen = forbidden
        try:
            report = replay.replay(SNAPSHOT)
        finally:
            socket.socket = real_socket
            urllib.request.urlopen = real_urlopen
        self.assertTrue(report["ok"])
        self.assertEqual(report["network_calls"], 0)
        self.assertEqual(report["model_calls"], 0)

    def test_replay_is_deterministic(self):
        first = replay.replay(SNAPSHOT)
        second = replay.replay(SNAPSHOT)
        self.assertEqual(first, second)
        self.assertEqual(first["t01_records"]["digest"], second["t01_records"]["digest"])

    def test_non_exhaustive_counts_are_leads_not_growth(self):
        report = replay.replay(SNAPSHOT)
        windows = report["windows"]
        self.assertGreater(len(windows), 0)
        for w in windows:
            self.assertIs(w["leads_only"], True, w["id"])
            self.assertIs(w["may_interpret_as_growth"], False, w["id"])
            self.assertIs(w["may_generalize_to_public"], False, w["id"])
            if w.get("exhaustiveNbHits") is False:
                self.assertEqual(w["count_status"], "non_exhaustive_lead_only", w["id"])
        # 43 reading present in the locked snapshot; 49 present in reconnaissance readings
        manifest = records.load_locked(SNAPSHOT)["manifest"]
        recon = [r["nbHits"] for r in manifest.get("reconnaissance_readings", [])]
        locked_values = [w["nbHits"] for w in windows if isinstance(w["nbHits"], int)]
        self.assertIn(43, locked_values + recon)
        self.assertIn(49, recon + locked_values)
        self.assertEqual(report["acceptance"][3]["detail"]["readings_49_present"], True)
        self.assertEqual(report["acceptance"][3]["detail"]["readings_43_present"], True)
        # every reconnaissance 49 reading is flagged non-exhaustive
        for reading in manifest["reconnaissance_readings"]:
            if reading["nbHits"] == 49:
                self.assertIs(reading["exhaustiveNbHits"], False)

    def test_missing_pages_are_unknown_never_zero_and_not_growth(self):
        manifest = copy.deepcopy(records.load_locked(SNAPSHOT)["manifest"])
        raw = dict(records.load_locked(SNAPSHOT)["raw"])
        # an entry whose raw body is missing entirely -> unknown, never 0
        raw["search-2024"] = b""
        windows = replay.summarize_windows(manifest, raw)
        w = [x for x in windows if x["id"] == "search-2024"][0]
        self.assertIn("unknown", w["nbHits"])
        self.assertEqual(w["count_status"], "unknown_never_zero")
        self.assertIs(w["may_interpret_as_growth"], False)
        # a paged entry (nbPages 3, page 0) is marked incomplete: missing pages unknown, never filled with 0
        p0 = [x for x in windows if x["id"] == "search-2024-2026-freeze-p0"][0]
        if isinstance(p0["nbPages"], int) and p0["nbPages"] > 1:
            self.assertFalse(p0["pages_complete"])
            self.assertIn("missing pages unknown", p0["note"])
            self.assertIs(p0["may_interpret_as_growth"], False)

    def test_dedupe_by_object_id_across_pages(self):
        report = replay.replay(SNAPSHOT)
        dedupe = report["dedupe"]
        self.assertEqual(dedupe["hits_per_entry"]["search-2024-2026-freeze-p0"], 20)
        self.assertEqual(dedupe["hits_per_entry"]["search-2024-2026-freeze-p1"], 20)
        self.assertEqual(dedupe["unique_object_ids"], len(set(dedupe["object_ids"])))
        self.assertLessEqual(dedupe["unique_object_ids"], sum(dedupe["hits_per_entry"].values()))
        self.assertEqual(dedupe["duplicates_removed"], sum(dedupe["hits_per_entry"].values()) - dedupe["unique_object_ids"])

    def test_dedupe_removes_real_duplicates(self):
        manifest = records.load_locked(SNAPSHOT)["manifest"]
        raw = dict(records.load_locked(SNAPSHOT)["raw"])
        # craft two entries that overlap by one objectID
        doc = json.loads(raw["search-2024"].decode("utf-8"))
        hit = doc["hits"][0]
        raw2 = {"a": json.dumps({"hits": [hit, {"objectID": "1"}]}).encode("utf-8"),
                "b": json.dumps({"hits": [hit, {"objectID": "2"}]}).encode("utf-8")}
        fake = {"entries": [{"id": "a", "kind": "search"}, {"id": "b", "kind": "search"}]}
        union, per, dups = replay.dedupe_hits(fake, raw2, ("a", "b"))
        self.assertEqual(sorted(union), sorted(["1", "2", str(hit["objectID"])]))
        self.assertEqual(dups, 1)
        self.assertEqual(per, {"a": 2, "b": 2})

    def test_t01_records_validate_and_keep_unknown_denominator_and_exhaustive_false(self):
        records_dir = os.path.join(SNAPSHOT, "records")
        report = taste.validate_snapshot(records_dir)
        self.assertEqual(report["records"]["observation"], 3)
        self.assertEqual(report["records"]["source"], 1)
        self.assertEqual(report["records"]["style"], 2)
        loaded = records.load_locked(SNAPSHOT)
        rebuilt = records.build_records(loaded)
        self.assertEqual(report["digest"], taste.canonical_digest({"files": [[rel, taste.canonical_digest(rebuilt[rel])] for rel in sorted(rebuilt)]}))
        for rel, doc in rebuilt.items():
            if doc.get("schema") == "harness.taste.observation/v1":
                self.assertEqual(doc["unit"], "comment_count")
                self.assertEqual(doc["unit_scale"], "count")
                self.assertIn("unknown", doc["denominator"])
                self.assertIn("unknown", doc["sample_size"])
                self.assertIs(doc["payload"]["exhaustiveNbHits"], False)
                self.assertIs(doc["payload"]["exhaustive"]["nbHits"], False)
                self.assertEqual(doc["event_at"], doc["window"]["end"])
                search_entry = [e for e in loaded["manifest"]["entries"] if e["kind"] == "search" and e["query"]["numericFilters"] == doc["payload"]["numericFilters"]][0]
                self.assertEqual(doc["collected_at"], search_entry["fetched_at"])
                self.assertIn("must not be read as growth", doc["evidence"]["notes"])
                self.assertIs(doc["synthetic"], False)

    def test_source_record_declares_can_and_cannot_establish(self):
        loaded = records.load_locked(SNAPSHOT)
        rebuilt = records.build_records(loaded)
        source = [d for d in rebuilt.values() if d.get("schema") == "harness.taste.source/v1"][0]
        self.assertEqual(source["kind"], "hackernews_algolia")
        self.assertIn("general public opinion", source["cannot_establish"])
        self.assertIn("growth or trend from non-exhaustive counts", source["cannot_establish"])
        self.assertIn("population fatigue without independent calibration", source["cannot_establish"])
        self.assertTrue(source["can_establish"])
        self.assertEqual(source["authorization_scope"], "public_no_auth")

    def test_private_data_scan_passes_on_records_and_raw(self):
        records_dir = os.path.join(SNAPSHOT, "records")
        for root, _dirs, names in os.walk(records_dir):
            for name in names:
                if name.endswith(".json"):
                    doc = json.load(open(os.path.join(root, name), encoding="utf-8"))
                    self.assertEqual(taste.private_content_hits(doc), [], name)
        raw_dir = os.path.join(SNAPSHOT, "raw")
        for name in os.listdir(raw_dir):
            if name.endswith(".json.txt"):
                doc = json.load(open(os.path.join(raw_dir, name), encoding="utf-8"))
                self.assertEqual(taste.private_content_hits(doc), [], name)
        manifest = json.load(open(os.path.join(SNAPSHOT, "manifest.json"), encoding="utf-8"))
        self.assertEqual(taste.private_content_hits(manifest), [])
        holdout = json.load(open(LABELS, encoding="utf-8"))
        self.assertEqual(taste.private_content_hits(holdout), [])

    def test_tampered_raw_is_refused(self):
        tmp = tempfile.mkdtemp(prefix="taste-t05-tamper-")
        self.addCleanup(shutil.rmtree, tmp, True)
        dst = os.path.join(tmp, "snap")
        shutil.copytree(SNAPSHOT, dst)
        path = os.path.join(dst, "raw", "item-45690934.json.txt")
        with open(path, "ab") as handle:
            handle.write(b" ")
        with self.assertRaises(ValueError):
            records.load_locked(dst)

    def test_replay_cli_prints_assertable_last_line(self):
        import subprocess
        proc = subprocess.run(
            [sys.executable, "-B", os.path.join(FATIGUE, "replay.py"), "--snapshot", SNAPSHOT],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        last = [line for line in proc.stdout.splitlines() if line.strip()][-1]
        self.assertTrue(last.startswith("taste-fatigue-ok "), last)
        self.assertIn("refs=3", last)
        self.assertIn("exhaustive=false", last)
        self.assertIn("windows=", last)
        self.assertIn("digest=", last)
        for name in ("acceptance_1_notch_fatigue_is_not_liquid_glass_fatigue",
                     "acceptance_2_47807730_and_45690934_keep_different_contexts",
                     "acceptance_3_non_exhaustive_43_49_are_leads_not_growth"):
            self.assertIn(name, proc.stdout)
        self.assertIn("ok - ref 49044238 object=notch", proc.stdout)
        self.assertIn("ok - ref 47807730 object=glassmorphism attitude=negative cause=template_sameness", proc.stdout)
        self.assertIn("ok - ref 45690934 object=glassmorphism attitude=positive cause=preference", proc.stdout)

    def test_replay_cli_json_reports_leads_only(self):
        import subprocess
        proc = subprocess.run(
            [sys.executable, "-B", os.path.join(FATIGUE, "replay.py"), "--snapshot", SNAPSHOT, "--json"],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        doc = json.loads(proc.stdout)
        self.assertTrue(doc["ok"])
        self.assertEqual(doc["network_calls"], 0)
        self.assertEqual(doc["model_calls"], 0)
        self.assertTrue(all(w["leads_only"] for w in doc["windows"]))


class FetchOfflineTest(unittest.TestCase):
    """The online fetch path is exercised only with a fake fetcher: no sockets."""

    def test_fetch_uses_injected_fetcher_and_never_touches_network(self):
        tmp = tempfile.mkdtemp(prefix="taste-t05-fetch-")
        self.addCleanup(shutil.rmtree, tmp, True)

        def fake_fetcher(url):
            if "/items/" in url:
                item_id = int(url.rsplit("/", 1)[-1])
                return {"status": 200, "headers": {"date": "x"}, "error": None,
                        "body": json.dumps({"id": item_id, "author": "a", "created_at": "2026-01-01T00:00:00Z",
                                            "text": "hi", "children": []}).encode("utf-8")}
            return {"status": 200, "headers": {"date": "x"}, "error": None,
                    "body": json.dumps({"nbHits": 0, "nbPages": 0, "hitsPerPage": 100, "page": 0,
                                        "exhaustiveNbHits": True, "exhaustive": {"nbHits": True}, "hits": []}).encode("utf-8")}

        real_socket = socket.socket
        socket.socket = lambda *a, **k: (_ for _ in ()).throw(AssertionError("socket opened"))
        try:
            manifest = fetch.fetch_all(tmp, fetcher=fake_fetcher, sleep=lambda s: None, now=lambda: "2026-12-24T00:00:00Z")
        finally:
            socket.socket = real_socket
        self.assertEqual(manifest["schema"], "harness.taste.hn-manifest/v1")
        self.assertEqual(len(manifest["entries"]), len(fetch.REFERENCE_ITEMS) + len(fetch.SEARCH_QUERIES))
        self.assertTrue(os.path.isfile(os.path.join(tmp, "manifest.json")))
        # fetch never writes T01 records
        self.assertFalse(os.path.exists(os.path.join(tmp, "records")))
        for entry in manifest["entries"]:
            self.assertTrue(os.path.isfile(os.path.join(tmp, entry["raw_path"])))
            self.assertEqual(entry["sha256"], taste.sha256_hex(open(os.path.join(tmp, entry["raw_path"]), "rb").read()))

    def test_fetch_records_error_and_unusable_body_as_unknown(self):
        tmp = tempfile.mkdtemp(prefix="taste-t05-fetch-bad-")
        self.addCleanup(shutil.rmtree, tmp, True)

        def fake_fetcher(url):
            if url.endswith("/items/45690934"):
                return {"status": 503, "headers": {}, "error": "http_503", "body": b""}
            if "search_by_date" in url and "created_at_i%3E%3D1704067200%2Ccreated_at_i%3C1735689600" in url:
                return {"status": 200, "headers": {}, "error": None, "body": b"not json"}
            return {"status": 200, "headers": {}, "error": None, "body": b"{}"}

        manifest = fetch.fetch_all(tmp, fetcher=fake_fetcher, sleep=lambda s: None, now=lambda: "2026-12-24T00:00:00Z")
        bad = [e for e in manifest["entries"] if e["id"] == "item-45690934"][0]
        self.assertEqual(bad["http_status"], 503)
        self.assertEqual(bad["error"], "http_503")
        unusable = [e for e in manifest["entries"] if e["id"] == "search-2024"][0]
        self.assertIn("unknown", unusable["pagination"])
        # building records from a failed fetch yields unknown value, never 0
        loaded = records.load_locked(tmp)
        rebuilt = records.build_records(loaded)
        obs = [d for d in rebuilt.values() if d.get("schema") == "harness.taste.observation/v1" and "2024" in d["id"]]
        self.assertEqual(len(obs), 1)
        self.assertIn("unknown", obs[0]["value"])
        self.assertNotEqual(obs[0]["value"], 0)

    def test_fetch_is_not_imported_by_replay_or_classify(self):
        for name in ("replay.py", "classify.py", "calibration.py", "records.py"):
            source = open(os.path.join(FATIGUE, name), encoding="utf-8").read()
            self.assertNotIn("import fetch", source, name)
            self.assertNotIn("urllib.request", source, name)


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
    print("taste fatigue tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
