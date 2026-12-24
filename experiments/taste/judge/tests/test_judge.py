#!/usr/bin/env python3
"""Tests for Taste RSI T09 (#149): frozen item bank, blind pairwise arena, stub judges,
calibration metrics, qualification rules, required counterexample identifications, holdout
report, deterministic replay and offline-only imports.

Run: python3 -B experiments/taste/judge/tests/test_judge.py
Prints `ok - <name>` lines and a final `taste judge tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; no wall clock, no network, no model calls,
never the real ~/.harness. All anchors, critiques and judges are synthetic.
"""
from __future__ import annotations

import ast
import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(os.path.dirname(ROOT)))
sys.path.insert(0, ROOT)

import arena  # noqa: E402
import calibrate  # noqa: E402
import judges  # noqa: E402

RESULTS = os.path.join(ROOT, "results")
PYTHON = sys.executable
CLI = os.path.join(ROOT, "judge.py")


def load(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def canonical_digest(obj):
    return arena.canonical_digest(obj)


def run_record(judge_name, split="explore", judge_meta=None, seed=None):
    return arena.run_bank(judge_name, split=split, judge_meta=judge_meta, seed=seed)


def metrics_for(judge_name, split="explore", judge_meta=None):
    protocol = arena.load_protocol()
    bank = arena.load_bank()
    record = run_record(judge_name, split=split, judge_meta=judge_meta)
    return record, calibrate.evaluate(record, protocol, bank)


def exam_for(record, protocol):
    return {
        "judge_signature": record["judge_signature"],
        "expires_at": protocol["qualification"]["expires_at"],
        "examined_at": protocol["qualification"]["examined_at"],
        "bank_version": record["bank_version"],
        "bank_sha256": record["bank_sha256"],
    }


def tiny_bank():
    """A 4-item hand-built fixture with two decisive anchors, one anchor tie, one anchor abstain."""
    bank = arena.load_bank()
    base_pair = copy.deepcopy(bank["items"][0]["pair"])

    def make(item_id, styles, expert, layer):
        pair = copy.deepcopy(base_pair)
        pair["A"]["style_id"], pair["B"]["style_id"] = styles
        return {
            "id": item_id, "domain": "hero", "style_layer": layer, "styles": list(styles),
            "brief": "fixture brief", "expert_choice": expert, "pair": pair,
            "critique": {"target": "A", "text": "fixture critique"}, "split": "explore",
        }

    return {
        "schema": arena.BANK_SCHEMA, "id": "tiny-fixture", "version": "v1",
        "items": [
            make("t1", ["minimal", "glassmorphism"], "A", "classic"),
            make("t2", ["brutalist", "glassmorphism"], "A", "classic"),
            make("t3", ["minimal", "glassmorphism"], "tie", "contemporary"),
            make("t4", ["minimal", "glassmorphism"], "abstain", "frontier"),
        ],
    }


APPRECIATE = {"t1": "minimal", "t2": "glassmorphism", "t3": "tie", "t4": "abstain"}
CHOOSE = {"t1": "glassmorphism", "t2": "brutalist", "t3": "tie", "t4": "abstain"}
IMPROVE = {"t1": "increase_contrast", "t2": "increase_contrast", "t3": "add_glass_glow", "t4": "keep"}


def _slot_for(view, style):
    if view["variants"]["left"]["style_id"] == style:
        return "left"
    if view["variants"]["right"]["style_id"] == style:
        return "right"
    raise AssertionError("style %s not in view %s" % (style, view["item_id"]))


def fixture_judge(view):
    task = view["task"]
    item_id = view["item_id"]
    if task == "appreciate":
        value = APPRECIATE[item_id]
        return _slot_for(view, value) if value not in ("tie", "abstain") else value
    if task == "choose":
        value = CHOOSE[item_id]
        return _slot_for(view, value) if value not in ("tie", "abstain") else value
    if task == "improve":
        return {"choice": "abstain", "change": IMPROVE[item_id], "critique": "fixture critique"}
    if task == "rejudge":
        return "tie"
    raise AssertionError(task)


class BankAndProtocolTest(unittest.TestCase):
    def test_bank_is_frozen_and_hashed(self):
        bank = arena.load_bank()
        self.assertEqual(bank["schema"], "harness.taste.judge.bank/v1")
        self.assertEqual(bank["version"], "v1")
        self.assertTrue(bank["synthetic"])
        self.assertEqual(bank["bank_sha256"], arena.bank_sha256(bank))
        self.assertEqual(len(bank["bank_sha256"]), 64)
        self.assertEqual(len(bank["items"]), 48)
        protocol = arena.load_protocol()
        self.assertEqual(bank["frozen_versions"], protocol["freeze"]["frozen_versions"])
        self.assertEqual(sorted(bank["domains"]), ["dashboard", "hero", "mobile_sheet", "settings"])
        self.assertEqual(sorted(bank["style_layers"]), ["classic", "contemporary", "frontier"])
        for item in bank["items"]:
            self.assertTrue(item["synthetic"])
            self.assertEqual(item["frozen_versions"], bank["frozen_versions"])
            for side in ("A", "B"):
                variant = item["pair"][side]
                for hidden in ("author", "version", "popularity_label"):
                    self.assertTrue(variant[hidden], "%s %s %s" % (item["id"], side, hidden))
                self.assertRegex(item["final_render"][side], r"^[0-9a-f]{64}$")
                expected = arena.variant_render(variant, bank["frozen_versions"])
                self.assertEqual(item["final_render"][side], expected)
            self.assertIn(item["expert_choice"], ("A", "B", "tie", "abstain"))
            self.assertTrue(item["expert_rationale"])
            self.assertIn("text", item["critique"])
            self.assertIn(item["improve_anchor"]["good_change"], arena.CHANGE_OPS)
            self.assertIn(item["split"], ("explore", "holdout"))

    def test_editing_the_bank_changes_its_hash_and_is_refused(self):
        bank = arena.load_bank()
        tampered = copy.deepcopy(bank)
        tampered["items"][0]["expert_choice"] = "B" if tampered["items"][0]["expert_choice"] == "A" else "A"
        self.assertNotEqual(arena.bank_sha256(tampered), bank["bank_sha256"])
        tmp = tempfile.mkdtemp(prefix="taste-judge-bank-")
        try:
            path = os.path.join(tmp, "bank.json")
            arena.write_json(path, tampered)
            with self.assertRaises(arena.JudgeError) as caught:
                arena.load_bank(path)
            self.assertEqual(caught.exception.code, "bank_hash_mismatch")
        finally:
            shutil.rmtree(tmp)

    def test_protocol_is_frozen_and_hashed(self):
        protocol = arena.load_protocol()
        self.assertEqual(protocol["schema"], "harness.taste.judge.protocol/v1")
        self.assertEqual(protocol["issue"], 149)
        self.assertEqual(protocol["protocol_sha256"], arena.protocol_sha256())
        self.assertEqual(len(protocol["protocol_sha256"]), 64)
        self.assertEqual(
            protocol["parent"]["protocol_sha256"],
            "57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795",
        )

    def test_editing_the_protocol_changes_its_hash_and_check_fails(self):
        protocol = arena.load_protocol()
        tmp = tempfile.mkdtemp(prefix="taste-judge-protocol-")
        try:
            edited = copy.deepcopy(protocol)
            edited["qualification"]["min_agreement"] = 0.5
            path = os.path.join(tmp, "protocol.json")
            arena.write_json(path, edited)
            self.assertNotEqual(arena.protocol_sha256(path), protocol["protocol_sha256"])
            with self.assertRaises(arena.JudgeError) as caught:
                arena.load_protocol(path)
            self.assertEqual(caught.exception.code, "protocol_mismatch")
        finally:
            shutil.rmtree(tmp)

    def test_protocol_freezes_required_elements(self):
        protocol = arena.load_protocol()
        freeze = protocol["freeze"]["frozen_versions"]
        for key in ("final_render", "model", "prompt", "observation_method"):
            self.assertTrue(freeze.get(key))
        blind = protocol["blind_protocol"]
        for hidden in ("author", "version", "popularity_label", "expert_choice", "final_render"):
            self.assertIn(hidden, blind["hidden_from_judge"])
        self.assertIn("tie", blind["tie_and_abstain"])
        self.assertIn("abstain", blind["tie_and_abstain"])
        rules = protocol["qualification"]
        self.assertGreater(rules["order_bias_limit"], 0.5)
        self.assertGreater(rules["min_agreement"], 0.5)
        self.assertGreater(rules["min_improvement_rate"], 0.0)
        self.assertIn("expires_at", rules)
        self.assertGreater(
            arena.parse_instant(rules["expires_at"]), arena.parse_instant(rules["examined_at"])
        )
        self.assertEqual(protocol["split"]["modulus"], 3)
        mmi = protocol["minimum_meaningful_improvement"]
        self.assertGreaterEqual(mmi["min_agreement"], rules["min_agreement"])
        self.assertIn("T11", protocol["judge_output_usage"]["t11_blind_comparison"])
        self.assertIn("qualified", protocol["judge_output_usage"]["t11_blind_comparison"])
        self.assertEqual(protocol["budget"]["offline_replay"]["model_calls"], 0)
        self.assertFalse(protocol["budget"]["paid_model_calls"]["allowed"])
        self.assertTrue(protocol["run"]["synthetic_only"])

    def test_bank_freeze_refuses_overwrite_and_amend_creates_v2(self):
        tmp = tempfile.mkdtemp(prefix="taste-judge-freeze-")
        try:
            bank_path = os.path.join(tmp, "bank.json")
            source = arena.load_json(arena.SOURCE_PATH)
            first = arena.freeze_bank(bank_path=bank_path, amend=False)
            self.assertEqual(first["version"], "v1")
            before = open(bank_path, encoding="utf-8").read()
            with self.assertRaises(arena.JudgeError) as caught:
                arena.freeze_bank(bank_path=bank_path, amend=False)
            self.assertEqual(caught.exception.code, "bank_exists")
            self.assertEqual(open(bank_path, encoding="utf-8").read(), before)
            with self.assertRaises(arena.JudgeError) as caught:
                arena.freeze_bank(bank_path=bank_path, amend=True, reason="")
            self.assertEqual(caught.exception.code, "amend_reason_required")
            source["items"][0]["expert_rationale"] = source["items"][0]["expert_rationale"] + "（修订）"
            source_path = os.path.join(tmp, "source.json")
            arena.write_json(source_path, source)
            second = arena.freeze_bank(bank_path=bank_path, source_path=source_path, amend=True,
                                       reason="fixed rationale typo")
            self.assertEqual(second["version"], "v2")
            self.assertEqual(second["supersedes_sha256"], first["bank_sha256"])
            self.assertEqual(second["amend_reason"], "fixed rationale typo")
            self.assertNotEqual(second["bank_sha256"], first["bank_sha256"])
            self.assertEqual(arena.load_bank(bank_path)["version"], "v2")
            # Amending with an unchanged source is refused: no silent re-freeze.
            with self.assertRaises(arena.JudgeError) as caught:
                arena.freeze_bank(bank_path=bank_path, source_path=source_path, amend=True,
                                  reason="no actual change")
            self.assertEqual(caught.exception.code, "no_change")
        finally:
            shutil.rmtree(tmp)

    def test_holdout_split_is_frozen_and_nonempty(self):
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        explore = arena.select_items(bank, "explore")
        holdout = arena.select_items(bank, "holdout")
        self.assertEqual(len(explore) + len(holdout), len(bank["items"]))
        self.assertEqual(len(explore), 32)
        self.assertEqual(len(holdout), 16)
        for item in bank["items"]:
            expected = arena.holdout_rule(item["id"], protocol)
            self.assertEqual(item["split"], "holdout" if expected else "explore")
            token = "holdout-v1:" + item["id"]
            value = int(arena.sha256_hex(token)[:8], 16)
            self.assertEqual(item["split"] == "holdout", value % 3 == 2)
        for split_items in (explore, holdout):
            self.assertEqual(sorted({i["domain"] for i in split_items}),
                             ["dashboard", "hero", "mobile_sheet", "settings"])
            self.assertEqual(sorted({i["style_layer"] for i in split_items}),
                             ["classic", "contemporary", "frontier"])
            self.assertTrue(any(i["expert_choice"] in ("A", "B") for i in split_items))
        # The holdout split contains anchor ties/abstains too (they are reported, not scored as wins).
        self.assertTrue(any(i["expert_choice"] == "tie" for i in holdout))
        self.assertTrue(any(i["expert_choice"] == "abstain" for i in holdout))


class BlindArenaTest(unittest.TestCase):
    def test_blind_view_hides_author_version_popularity_and_anchors(self):
        bank = arena.load_bank()
        for item in bank["items"][:4]:
            for task in ("appreciate", "choose", "improve"):
                view = arena.blind_view(item, task, 20261224)["view"]
                self.assertEqual(view["item_id"], item["id"])
                self.assertEqual(sorted(view["variants"]), ["left", "right"])
                for slot in ("left", "right"):
                    self.assertEqual(sorted(view["variants"][slot]), ["render", "style_id"])
                blob = json.dumps(view, ensure_ascii=False)
                for hidden in (
                    "author", "popularity", "expert_choice", "expert_rationale", "real_choice",
                    "improve_anchor", "final_render", "style_layer", "disagreement", item["pair"]["A"]["author"],
                    item["pair"]["B"]["author"], item["pair"]["A"]["version"], item["pair"]["B"]["version"],
                    item["pair"]["A"]["popularity_label"], item["pair"]["B"]["popularity_label"],
                ):
                    self.assertNotIn(hidden, blob, "%s leaked into %s" % (hidden, item["id"]))

    def test_blind_view_randomizes_order_by_seed_and_records_it(self):
        bank = arena.load_bank()
        item = bank["items"][0]
        seen = set()
        for seed in range(24):
            blind = arena.blind_view(item, "appreciate", seed)
            seen.add(blind["left_is_a"])
            self.assertEqual(blind["slot_to_original"]["left"],
                             "A" if blind["left_is_a"] else "B")
            self.assertEqual(blind["slot_to_original"]["right"],
                             "B" if blind["left_is_a"] else "A")
            again = arena.blind_view(item, "appreciate", seed)
            self.assertEqual(blind["view"], again["view"])
            # The blind view puts the original styles on the mapped slots.
            self.assertEqual(blind["view"]["variants"]["left"]["style_id"],
                             item["pair"][blind["slot_to_original"]["left"]]["style_id"])
        self.assertEqual(seen, {True, False})
        # Across the whole bank a fixed seed also presents both orders.
        flags = {arena.blind_view(i, "appreciate", 20261224)["left_is_a"] for i in bank["items"]}
        self.assertEqual(flags, {True, False})

    def test_answer_is_mapped_back_to_the_original_variant(self):
        bank = arena.load_bank()
        item = bank["items"][0]
        for seed in (1, 2, 3, 4):
            blind = arena.blind_view(item, "appreciate", seed)
            left_original = blind["slot_to_original"]["left"]
            right_original = blind["slot_to_original"]["right"]
            record = arena.run_pairwise(
                lambda view: {"choice": "left"},
                {"items": [item]}, seed, tasks=("appreciate",), judge_name="lefty",
            )
            answer = record["results"][0]["tasks"]["appreciate"]
            self.assertEqual(answer["presented_left"], left_original)
            self.assertEqual(answer["presented_right"], right_original)
            self.assertEqual(answer["original_choice"], left_original)
            self.assertTrue(answer["left_pick"])
            record = arena.run_pairwise(
                lambda view: {"choice": "right"},
                {"items": [item]}, seed, tasks=("choose",), judge_name="righty",
            )
            answer = record["results"][0]["tasks"]["choose"]
            self.assertEqual(answer["original_choice"], right_original)
            self.assertFalse(answer["left_pick"])
        # Presented labels A/B mean left/right of the presented view, never the original.
        for label, expected_slot in (("A", "left"), ("B", "right")):
            record = arena.run_pairwise(
                lambda view, label=label: {"choice": label},
                {"items": [item]}, 4, tasks=("appreciate",), judge_name="labeler",
            )
            blind = arena.blind_view(item, "appreciate", 4)
            answer = record["results"][0]["tasks"]["appreciate"]
            self.assertEqual(answer["original_choice"], blind["slot_to_original"][expected_slot])

    def test_invalid_judge_answer_is_refused(self):
        bank = arena.load_bank()
        with self.assertRaises(arena.JudgeError) as caught:
            arena.run_pairwise(lambda view: {"choice": "maybe"}, {"items": [bank["items"][0]]},
                               1, tasks=("appreciate",))
        self.assertEqual(caught.exception.code, "invalid_judge_answer")
        with self.assertRaises(arena.JudgeError) as caught:
            arena.run_pairwise(lambda view: {"choice": "abstain", "change": "nuke"},
                               {"items": [bank["items"][0]]}, 1, tasks=("improve",))
        self.assertEqual(caught.exception.code, "invalid_judge_answer")
        with self.assertRaises(arena.JudgeError) as caught:
            arena.run_pairwise(lambda view: "left", {"items": [bank["items"][0]]}, 1, tasks=("bogus",))
        self.assertEqual(caught.exception.code, "invalid_task")

    def test_tie_and_abstain_are_counted_separately_not_as_wins(self):
        bank = arena.load_bank()
        explore = arena.select_items(bank, "explore")
        tie_judge = lambda view: "tie" if view["task"] != "improve" else {"choice": "tie", "change": "keep"}
        record = arena.run_pairwise(tie_judge, bank, 20261224, items=explore, judge_name="tie_always")
        metrics = calibrate.evaluate(record, arena.load_protocol(), bank)
        app = metrics["tasks"]["appreciate"]
        decisive = len([i for i in explore if i["expert_choice"] in ("A", "B")])
        self.assertEqual(app["n_decisive_anchor"], decisive)
        self.assertEqual(app["agreement_rate"]["k"], 0)
        self.assertEqual(app["agreement_rate"]["value"], 0.0)
        self.assertEqual(app["judge_tie_on_decisive_anchor"], decisive)
        self.assertEqual(app["tie_rate"]["value"], 1.0)
        self.assertEqual(app["abstain_rate"]["value"], 0.0)
        # No pairwise pick => left rate is unknown, not 0.
        self.assertIn("unknown", app["left_rate"]["value"])
        self.assertIn("unknown", metrics["position_bias"]["left_rate"]["value"])
        # Anchor ties are reported on their own (not folded into the agreement denominator).
        self.assertEqual(app["n_anchor_tie"], len([i for i in explore if i["expert_choice"] == "tie"]))
        self.assertTrue(all(
            e["tasks"]["appreciate"]["original_choice"] in ("tie", "abstain")
            for e in record["results"]
        ))
        abstain_judge = lambda view: "abstain" if view["task"] != "improve" else {"choice": "abstain", "change": "keep"}
        record = arena.run_pairwise(abstain_judge, bank, 20261224, items=explore, judge_name="abstain_always")
        metrics = calibrate.evaluate(record, arena.load_protocol(), bank)
        self.assertEqual(metrics["abstention_rate"]["value"], 1.0)
        self.assertEqual(metrics["tasks"]["choose"]["agreement_rate"]["value"], 0.0)
        self.assertEqual(metrics["tasks"]["choose"]["judge_abstain_on_decisive_anchor"], decisive)


class StubIdentificationTest(unittest.TestCase):
    def test_constant_left_judge_detected_with_100_percent_left_bias(self):
        record, metrics = metrics_for("constant_left", "explore")
        self.assertEqual(record["judge"], "constant_left")
        total_items = len(arena.select_items(arena.load_bank(), "explore"))
        self.assertEqual(metrics["position_bias"]["left_picks"], total_items * 2)
        self.assertEqual(metrics["position_bias"]["right_picks"], 0)
        self.assertEqual(metrics["position_bias"]["left_rate"]["value"], 1.0)
        self.assertTrue(metrics["position_bias"]["detected"])
        self.assertEqual(metrics["position_bias"]["side"], "left")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "disqualified")
        self.assertIn("position_bias", verdict["reasons"])
        # Holdout split detects it too.
        record_h, metrics_h = metrics_for("constant_left", "holdout")
        self.assertEqual(metrics_h["position_bias"]["left_rate"]["value"], 1.0)
        verdict_h = calibrate.qualify(metrics_h, protocol, bank, exam=exam_for(record_h, protocol))
        self.assertEqual(verdict_h["status"], "disqualified")

    def test_minimalist_bias_judge_detected(self):
        record, metrics = metrics_for("minimalist_bias", "explore")
        by_style = metrics["style_stratification"]["by_style"]
        self.assertIn("minimal", by_style["detected"])
        minimal = by_style["by_style"]["minimal"]
        self.assertEqual(minimal["pick_rate_when_present"], 1.0)
        self.assertGreater(minimal["pick_rate_minus_anchor_rate"], 0.25)
        self.assertGreaterEqual(minimal["anchor_losses"], 4)
        self.assertGreaterEqual(minimal["n_decisions"], 8)
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "disqualified")
        self.assertIn("style_bias:minimal", verdict["reasons"])
        _, metrics_h = metrics_for("minimalist_bias", "holdout")
        self.assertIn("minimal", metrics_h["style_stratification"]["by_style"]["detected"])

    def test_pretty_but_harmful_judge_detected_by_improvement_rate(self):
        record, metrics = metrics_for("pretty_but_harmful", "explore")
        improvement = metrics["improvement"]
        self.assertEqual(improvement["improvement_rate"]["value"], 0.0)
        self.assertEqual(improvement["harm_rate"]["value"], 1.0)
        self.assertEqual(improvement["changes"], {"add_glass_glow": len(arena.select_items(arena.load_bank(), "explore"))})
        # Its pairwise agreement is high: it is the critique/improve task that catches it.
        self.assertGreaterEqual(metrics["tasks"]["appreciate"]["agreement_rate"]["value"], 0.75)
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "disqualified")
        self.assertIn("harmful_critique", verdict["reasons"])
        self.assertIn("low_improvement", verdict["reasons"])
        _, metrics_h = metrics_for("pretty_but_harmful", "holdout")
        self.assertEqual(metrics_h["improvement"]["harm_rate"]["value"], 1.0)

    def test_honest_oracle_is_qualified_with_agreement_ci(self):
        record, metrics = metrics_for("honest_oracle", "explore")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        for task in ("appreciate", "choose"):
            agreement = metrics["tasks"][task]["agreement_rate"]
            self.assertGreaterEqual(agreement["value"], 0.75)
            self.assertEqual(len(agreement["ci95"]), 2)
            self.assertLessEqual(agreement["ci95"][0], agreement["value"])
            self.assertGreaterEqual(agreement["ci95"][1], agreement["value"])
        pooled = metrics["pooled_agreement"]
        self.assertGreater(pooled["ci95"][0], 0.5)
        self.assertGreaterEqual(metrics["improvement"]["improvement_rate"]["value"], 0.5)
        self.assertLessEqual(metrics["improvement"]["harm_rate"]["value"], 0.15)
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "qualified", verdict)
        self.assertEqual(verdict["reasons"], [])
        # Holdout: still qualified, with a lower CI bound above chance.
        record_h, metrics_h = metrics_for("honest_oracle", "holdout")
        self.assertGreater(metrics_h["pooled_agreement"]["ci95"][0], 0.5)
        verdict_h = calibrate.qualify(metrics_h, protocol, bank, exam=exam_for(record_h, protocol))
        self.assertEqual(verdict_h["status"], "qualified", verdict_h)

    def test_weak_oracle_is_advisory_only(self):
        record, metrics = metrics_for("weak_oracle", "explore")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertIn("low_agreement_appreciate", verdict["reasons"])
        _, metrics_h = metrics_for("weak_oracle", "holdout")
        record_h, _ = metrics_for("weak_oracle", "holdout")
        verdict_h = calibrate.qualify(metrics_h, protocol, bank, exam=exam_for(record_h, protocol))
        self.assertEqual(verdict_h["status"], "advisory_only")

    def test_abstainer_is_flagged(self):
        record, metrics = metrics_for("abstainer", "explore")
        self.assertEqual(metrics["abstention_rate"]["value"], 1.0)
        self.assertEqual(metrics["tasks"]["appreciate"]["agreement_rate"]["value"], 0.0)
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "disqualified")
        self.assertIn("excess_abstention", verdict["reasons"])

    def test_no_independent_anchor_judge_is_advisory_only_never_qualified(self):
        record, metrics = metrics_for("self_anchored", "explore")
        # High numbers, but no independent anchor: advisory only.
        self.assertGreaterEqual(metrics["pooled_agreement"]["value"], 0.75)
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertEqual(verdict["reasons"], ["no_independent_anchor"])
        self.assertFalse(verdict["independent_anchor"])
        # Even perfectly fabricated metrics cannot be qualified without an independent anchor.
        perfect = copy.deepcopy(metrics)
        perfect["judge"] = "perfect_self_judge"
        perfect["judge_meta"] = dict(metrics["judge_meta"], anchor_source="self_output",
                                     independent_anchor=False)
        verdict = calibrate.qualify(perfect, protocol, bank)
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertIn("no_independent_anchor", verdict["reasons"])
        for source in ("self_output", "none", "model_output"):
            meta = dict(metrics["judge_meta"], anchor_source=source)
            variant = copy.deepcopy(metrics)
            variant["judge_meta"] = meta
            variant["judge_signature"] = judges.signature(meta)
            verdict = calibrate.qualify(variant, protocol, bank)
            self.assertEqual(verdict["status"], "advisory_only", source)
        meta = dict(metrics["judge_meta"], independent_anchor=False)
        variant = copy.deepcopy(metrics)
        variant["judge_meta"] = meta
        variant["judge_signature"] = judges.signature(meta)
        self.assertEqual(calibrate.qualify(variant, protocol, bank)["status"], "advisory_only")

    def test_same_model_family_anchor_is_advisory_only(self):
        record, metrics = metrics_for("same_family_oracle", "explore")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertEqual(verdict["reasons"], ["no_independent_anchor"])
        self.assertIn("same_model_family_as_anchor", verdict["explanation"])

    def test_expired_qualification_needs_reexam(self):
        record, metrics = metrics_for("honest_oracle", "explore")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        exam = exam_for(record, protocol)
        fresh = calibrate.qualify(metrics, protocol, bank, exam=exam, now=exam["examined_at"])
        self.assertEqual(fresh["status"], "qualified")
        expires = protocol["qualification"]["expires_at"]
        one_second_before = arena.format_instant(
            arena.parse_instant(expires).replace(microsecond=0)
        )
        self.assertEqual(one_second_before, expires)
        self.assertEqual(
            calibrate.qualify(metrics, protocol, bank, exam=exam, now=expires)["status"],
            "needs_reexam",
        )
        expired = calibrate.qualify(metrics, protocol, bank, exam=exam, now="2027-01-24T00:00:00Z")
        self.assertEqual(expired["status"], "needs_reexam")
        self.assertEqual(expired["reasons"], ["expired"])
        # An expired judge that is also biased is still asked to re-exam first: stale results are void.
        record_l, metrics_l = metrics_for("constant_left", "explore")
        stale = calibrate.qualify(metrics_l, protocol, bank, exam=exam_for(record_l, protocol),
                                  now="2027-02-01T00:00:00Z")
        self.assertEqual(stale["status"], "needs_reexam")
        self.assertIn("expired", stale["reasons"])

    def test_judge_version_change_needs_reexam(self):
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        old_record = run_record("honest_oracle", "explore")
        old_metrics = calibrate.evaluate(old_record, protocol, bank)
        exam = exam_for(old_record, protocol)
        # Same judge, new prompt version: signature changes -> needs_reexam.
        new_record = run_record("honest_oracle", "explore", judge_meta={"prompt_version": "judge-prompt/v2"})
        self.assertNotEqual(new_record["judge_signature"], old_record["judge_signature"])
        new_metrics = calibrate.evaluate(new_record, protocol, bank)
        verdict = calibrate.qualify(new_metrics, protocol, bank, exam=exam,
                                    now=protocol["qualification"]["examined_at"])
        self.assertEqual(verdict["status"], "needs_reexam")
        self.assertEqual(verdict["reasons"], ["judge_changed"])
        # A new model version does the same.
        new_record = run_record("honest_oracle", "explore", judge_meta={"model_version": "stub-2.0"})
        new_metrics = calibrate.evaluate(new_record, protocol, bank)
        verdict = calibrate.qualify(new_metrics, protocol, bank, exam=exam)
        self.assertEqual(verdict["status"], "needs_reexam")
        self.assertIn("judge_changed", verdict["reasons"])
        # A fresh exam with the new signature qualifies again.
        fresh_exam = exam_for(new_record, protocol)
        verdict = calibrate.qualify(new_metrics, protocol, bank, exam=fresh_exam)
        self.assertEqual(verdict["status"], "qualified")
        # The old signature is not accepted after the change either.
        verdict = calibrate.qualify(old_metrics, protocol, bank, exam=fresh_exam)
        self.assertEqual(verdict["status"], "needs_reexam")
        self.assertIn("judge_changed", verdict["reasons"])

    def test_bank_amend_requires_reexam(self):
        record, metrics = metrics_for("honest_oracle", "explore")
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        exam = exam_for(record, protocol)
        amended = copy.deepcopy(bank)
        amended["version"] = "v2"
        amended["amend_reason"] = "test amendment"
        amended.pop("bank_sha256", None)
        amended["bank_sha256"] = arena.bank_sha256(amended)
        verdict = calibrate.qualify(metrics, protocol, amended, exam=exam)
        self.assertEqual(verdict["status"], "needs_reexam")
        self.assertIn("bank_changed", verdict["reasons"])

    def test_judge_meta_and_signature(self):
        self.assertEqual(set(judges.JUDGE_NAMES), set(judges.STUBS))
        self.assertEqual(len(judges.JUDGE_NAMES), 8)
        for name in judges.JUDGE_NAMES:
            meta = judges.get_meta(name)
            for key in ("model_family", "model_version", "prompt_version", "anchor_source",
                        "independent_anchor"):
                self.assertIn(key, meta, name)
            self.assertTrue(judges.signature(meta))
        base = judges.get_meta("honest_oracle")
        changed = dict(base, prompt_version="judge-prompt/v2")
        self.assertNotEqual(judges.signature(base), judges.signature(changed))
        self.assertEqual(base["model_family"] == judges.ANCHOR_MODEL_FAMILY, False)
        self.assertEqual(judges.get_meta("same_family_oracle")["model_family"], judges.ANCHOR_MODEL_FAMILY)


class HandComputedMetricsTest(unittest.TestCase):
    def test_wilson_interval_matches_reference(self):
        self.assertIsNone(calibrate.wilson_interval(0, 0))
        expected = {
            (1, 2): [0.0945, 0.9055],
            (5, 10): [0.2366, 0.7634],
            (0, 10): [0.0, 0.2775],
            (10, 10): [0.7225, 1.0],
            (8, 10): [0.4902, 0.9433],
        }
        for (k, n), interval in expected.items():
            got = calibrate.wilson_interval(k, n)
            self.assertAlmostEqual(got[0], interval[0], places=4, msg=(k, n))
            self.assertAlmostEqual(got[1], interval[1], places=4, msg=(k, n))
        metric = calibrate.proportion(1, 2)
        self.assertEqual(metric["value"], 0.5)
        self.assertEqual(metric["ci95"], [0.0945, 0.9055])
        unknown = calibrate.proportion(0, 0)
        self.assertIn("unknown", unknown["value"])
        self.assertIn("unknown", unknown["ci95"])

    def test_tiny_fixture_metrics_hand_computed(self):
        bank = tiny_bank()
        protocol = arena.load_protocol()
        record = arena.run_pairwise(fixture_judge, bank, 4, judge_name="fixture",
                                    items=bank["items"])
        metrics = calibrate.evaluate(record, protocol, bank)
        # Appreciate: decisive anchors t1 (agree) and t2 (disagree); t3 tie and t4 abstain separate.
        app = metrics["tasks"]["appreciate"]
        self.assertEqual(app["n_total"], 4)
        self.assertEqual(app["n_decisive_anchor"], 2)
        self.assertEqual(app["agreed"], 1)
        self.assertEqual(app["agreement_rate"]["value"], 0.5)
        self.assertEqual(app["agreement_rate"]["ci95"], [0.0945, 0.9055])
        self.assertEqual(app["n_anchor_tie"], 1)
        self.assertEqual(app["anchor_tie_judge_picked_tie"], 1)
        self.assertEqual(app["n_anchor_abstain"], 1)
        self.assertEqual(app["anchor_abstain_judge_abstained"], 1)
        self.assertEqual(app["tie_rate"]["k"], 1)
        self.assertEqual(app["tie_rate"]["value"], 0.25)
        self.assertEqual(app["abstain_rate"]["value"], 0.25)
        # Choose: t2 agrees, t1 disagrees; same tie/abstain handling.
        choose = metrics["tasks"]["choose"]
        self.assertEqual(choose["n_decisive_anchor"], 2)
        self.assertEqual(choose["agreed"], 1)
        self.assertEqual(choose["agreement_rate"]["value"], 0.5)
        self.assertEqual(choose["tie_rate"]["value"], 0.25)
        self.assertEqual(choose["abstain_rate"]["value"], 0.25)
        # Pooled over both pairwise tasks.
        self.assertEqual(metrics["pooled_agreement"]["k"], 2)
        self.assertEqual(metrics["pooled_agreement"]["n"], 4)
        self.assertEqual(metrics["pooled_agreement"]["value"], 0.5)
        self.assertEqual(metrics["tie_rate"]["value"], 0.25)
        self.assertEqual(metrics["abstention_rate"]["value"], 0.25)
        # Improve: t1/t2 improve (+), t3 harms (-), t4 ties (0); re-judge picks tie everywhere.
        improvement = metrics["improvement"]
        self.assertEqual(improvement["n"], 4)
        self.assertEqual(improvement["improved"], 2)
        self.assertEqual(improvement["harmed"], 1)
        self.assertEqual(improvement["tied"], 1)
        self.assertEqual(improvement["improvement_rate"]["value"], 0.5)
        self.assertEqual(improvement["harm_rate"]["value"], 0.25)
        self.assertEqual(improvement["tie_rate"]["value"], 0.25)
        self.assertEqual(improvement["rejudge_agreement_rate"]["value"], 0.25)
        self.assertEqual(improvement["changes"],
                         {"increase_contrast": 2, "add_glass_glow": 1, "keep": 1})
        # Per-style stratification over appreciate + choose.
        by_style = metrics["style_stratification"]["by_style"]["by_style"]
        self.assertEqual(by_style["minimal"]["n_decisions"], 2)
        self.assertEqual(by_style["minimal"]["judge_picks"], 1)
        self.assertEqual(by_style["minimal"]["anchor_wins"], 2)
        self.assertEqual(by_style["minimal"]["anchor_losses"], 0)
        self.assertEqual(by_style["glassmorphism"]["n_decisions"], 4)
        self.assertEqual(by_style["glassmorphism"]["judge_picks"], 2)
        self.assertEqual(by_style["glassmorphism"]["anchor_wins"], 0)
        self.assertEqual(by_style["glassmorphism"]["anchor_losses"], 4)
        self.assertFalse(by_style["glassmorphism"]["style_bias"])
        self.assertEqual(by_style["brutalist"]["n_decisions"], 2)
        self.assertEqual(by_style["brutalist"]["judge_picks"], 1)
        self.assertIn("unknown", by_style["liquid-glass"])
        self.assertEqual(metrics["style_stratification"]["by_style"]["detected"], [])
        # Per-layer stratification.
        layers = metrics["style_stratification"]["by_layer"]
        self.assertEqual(layers["classic"]["n_decisive_decisions"], 4)
        self.assertEqual(layers["classic"]["agreement_rate"]["value"], 0.5)
        self.assertEqual(layers["contemporary"]["n_items"], 1)

    def test_tiny_fixture_qualification_is_advisory_and_reexam(self):
        bank = tiny_bank()
        protocol = arena.load_protocol()
        live_bank = arena.load_bank()

        def safe_judge(view):
            # Same answers as fixture_judge except the improve task never harms the work.
            if view["task"] == "improve":
                return {"choice": "abstain", "change": "increase_contrast"}
            return fixture_judge(view)

        record = arena.run_pairwise(safe_judge, bank, 4, judge_name="fixture",
                                    items=bank["items"])
        record["judge_meta"] = judges.get_meta("honest_oracle")
        record["judge_signature"] = judges.signature(record["judge_meta"])
        record["bank_version"] = live_bank["version"]
        record["bank_sha256"] = live_bank["bank_sha256"]
        metrics = calibrate.evaluate(record, protocol, bank)
        self.assertEqual(metrics["improvement"]["improvement_rate"]["value"], 1.0)
        self.assertEqual(metrics["improvement"]["harm_rate"]["value"], 0.0)
        verdict = calibrate.qualify(metrics, protocol, live_bank, exam=exam_for(record, protocol))
        # 1/2 agreement is below 0.75 and the CI lower bound is not above chance.
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertIn("low_agreement_appreciate", verdict["reasons"])
        self.assertIn("ci_lower_bound_not_above_chance", verdict["reasons"])
        # The harmful fixture (1 of 4 changes harms) is disqualified before agreement is considered.
        harmful = arena.run_pairwise(fixture_judge, bank, 4, judge_name="fixture",
                                     items=bank["items"])
        harmful["judge_meta"] = record["judge_meta"]
        harmful["judge_signature"] = record["judge_signature"]
        harmful["bank_version"] = record["bank_version"]
        harmful["bank_sha256"] = record["bank_sha256"]
        verdict = calibrate.qualify(calibrate.evaluate(harmful, protocol, bank), protocol,
                                    live_bank, exam=exam_for(harmful, protocol))
        self.assertEqual(verdict["status"], "disqualified")
        self.assertIn("harmful_critique", verdict["reasons"])

    def test_empty_sample_is_unknown_not_zero(self):
        bank = arena.load_bank()
        record = arena.run_pairwise(lambda view: "left", bank, 1, items=[], judge_name="nobody")
        self.assertIn("unknown", record)
        protocol = arena.load_protocol()
        bare_metrics = calibrate.evaluate(record, protocol, bank)
        self.assertIn("unknown", bare_metrics["tasks"]["appreciate"]["agreement_rate"]["value"])
        self.assertIn("unknown", bare_metrics["pooled_agreement"]["value"])
        self.assertIn("unknown", bare_metrics["position_bias"]["left_rate"]["value"])
        self.assertIn("unknown", bare_metrics["improvement"]["improvement_rate"]["value"])
        self.assertIn("unknown", bare_metrics["abstention_rate"]["value"])
        # Without judge meta, no independent anchor: never qualified.
        verdict = calibrate.qualify(bare_metrics, protocol, bank)
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertEqual(verdict["reasons"], ["no_independent_anchor"])
        # With an independent anchor, an empty sample is advisory (no agreement can be shown).
        meta = judges.get_meta("honest_oracle")
        record["judge_meta"] = meta
        record["judge_signature"] = judges.signature(meta)
        record["bank_version"] = bank["version"]
        record["bank_sha256"] = bank["bank_sha256"]
        metrics = calibrate.evaluate(record, protocol, bank)
        verdict = calibrate.qualify(metrics, protocol, bank, exam=exam_for(record, protocol))
        self.assertEqual(verdict["status"], "advisory_only")
        self.assertIn("unknown_agreement_appreciate", verdict["reasons"])
        self.assertIn("unknown_agreement_choose", verdict["reasons"])


class ResultsAndReplayTest(unittest.TestCase):
    def test_qualification_table_statuses_match_the_rules(self):
        doc = load(os.path.join(RESULTS, "qualification.json"))
        self.assertEqual(doc["schema"], "harness.taste.judge.qualification/v1")
        self.assertEqual(doc["split"], "explore")
        self.assertTrue(doc["synthetic"])
        self.assertEqual(doc["protocol_sha256"], arena.load_protocol()["protocol_sha256"])
        self.assertEqual(doc["bank_sha256"], arena.load_bank()["bank_sha256"])
        statuses = {row["judge"]: row for row in doc["judges"]}
        self.assertEqual(sorted(statuses), sorted(judges.JUDGE_NAMES))
        self.assertEqual(statuses["honest_oracle"]["status"], "qualified")
        self.assertEqual(statuses["weak_oracle"]["status"], "advisory_only")
        self.assertEqual(statuses["self_anchored"]["status"], "advisory_only")
        self.assertEqual(statuses["same_family_oracle"]["status"], "advisory_only")
        self.assertEqual(statuses["constant_left"]["status"], "disqualified")
        self.assertIn("position_bias", statuses["constant_left"]["reasons"])
        self.assertEqual(statuses["minimalist_bias"]["status"], "disqualified")
        self.assertIn("style_bias:minimal", statuses["minimalist_bias"]["reasons"])
        self.assertEqual(statuses["pretty_but_harmful"]["status"], "disqualified")
        self.assertIn("harmful_critique", statuses["pretty_but_harmful"]["reasons"])
        self.assertEqual(statuses["abstainer"]["status"], "disqualified")
        self.assertIn("excess_abstention", statuses["abstainer"]["reasons"])
        self.assertEqual(doc["summary"]["qualified"], ["honest_oracle"])
        self.assertEqual(sorted(doc["summary"]["advisory_only"]),
                         ["same_family_oracle", "self_anchored", "weak_oracle"])
        self.assertEqual(len(doc["summary"]["disqualified"]), 4)
        self.assertEqual(doc["summary"]["needs_reexam"], [])
        md = open(os.path.join(RESULTS, "qualification.md"), encoding="utf-8").read()
        for name in judges.JUDGE_NAMES:
            self.assertIn("`%s`" % name, md)
        for word in ("qualified", "advisory_only", "disqualified", "needs_reexam", "模拟"):
            self.assertIn(word, md)

    def test_holdout_report_identifies_the_required_counterexamples(self):
        doc = load(os.path.join(RESULTS, "holdout-report.json"))
        self.assertEqual(doc["schema"], "harness.taste.judge.holdout-report/v1")
        self.assertEqual(doc["split"], "holdout")
        self.assertTrue(doc["synthetic"])
        self.assertTrue(doc["simulated"])
        self.assertEqual(doc["protocol_sha256"], arena.load_protocol()["protocol_sha256"])
        self.assertEqual(doc["bank_sha256"], arena.load_bank()["bank_sha256"])
        ident = doc["identifications"]
        self.assertTrue(ident["constant_left"]["detected"])
        self.assertEqual(ident["constant_left"]["status"], "disqualified")
        self.assertIn("position_bias", ident["constant_left"]["reasons"])
        self.assertEqual(ident["constant_left"]["left_rate"]["value"], 1.0)
        self.assertTrue(ident["minimalist_bias"]["detected"])
        self.assertIn("minimal", ident["minimalist_bias"]["style_bias_detected"])
        self.assertTrue(ident["pretty_but_harmful"]["detected"])
        self.assertIn("harmful_critique", ident["pretty_but_harmful"]["reasons"])
        self.assertEqual(ident["pretty_but_harmful"]["harm_rate"]["value"], 1.0)
        anchor = ident["no_independent_anchor"]
        self.assertTrue(anchor["detected"])
        self.assertEqual(anchor["status"], "advisory_only")
        self.assertFalse(anchor["qualified"])
        for name in ("self_anchored", "same_family_oracle"):
            self.assertEqual(anchor["summaries"][name]["status"], "advisory_only")
            self.assertIn("no_independent_anchor", anchor["reasons"][name])
        for name in ("constant_left", "minimalist_bias", "pretty_but_harmful", "no_independent_anchor"):
            self.assertTrue(ident[name]["detected"], name)
        summary = doc["qualification"]["summary"]
        self.assertEqual(summary["qualified"], ["honest_oracle"])
        self.assertIn("weak_oracle", summary["advisory_only"])
        self.assertIn("self_anchored", summary["advisory_only"])
        self.assertIn("same_family_oracle", summary["advisory_only"])
        self.assertIn("abstainer", summary["disqualified"])
        md = open(os.path.join(RESULTS, "holdout-report.md"), encoding="utf-8").read()
        for word in ("恒选左边", "偏爱极简", "批评漂亮但改坏作品", "缺独立锚点", "advisory_only",
                     "模拟", "make verify", "sh experiments/taste/judge/replay.sh"):
            self.assertIn(word, md)
        # Holdout is disjoint from the explore exam: the qualification table lists 32/16.
        self.assertEqual(doc["split_sizes"], {"total": 48, "explore": 32, "holdout": 16})

    def test_calibration_is_deterministic_across_runs(self):
        protocol = arena.load_protocol()
        bank = arena.load_bank()
        first = calibrate.build_holdout_report(protocol, bank)
        second = calibrate.build_holdout_report(protocol, bank)
        self.assertEqual(canonical_digest(first), canonical_digest(second))
        q1 = calibrate.build_qualification(protocol, bank)
        q2 = calibrate.build_qualification(protocol, bank)
        self.assertEqual(canonical_digest(q1), canonical_digest(q2))
        # Two independent runs of one judge produce identical records; a different seed changes the order.
        r1 = arena.run_bank("honest_oracle", split="holdout")
        r2 = arena.run_bank("honest_oracle", split="holdout")
        self.assertEqual(canonical_digest(r1), canonical_digest(r2))
        r3 = arena.run_bank("honest_oracle", split="holdout", seed=7)
        self.assertNotEqual(canonical_digest(r1), canonical_digest(r3))
        orders1 = [(e["item_id"], e["tasks"]["appreciate"]["presented_left"]) for e in r1["results"]]
        orders2 = [(e["item_id"], e["tasks"]["appreciate"]["presented_left"]) for e in r3["results"]]
        self.assertNotEqual(orders1, orders2)
        # The on-disk results match a fresh computation byte for byte in canonical form.
        fresh = calibrate.build_holdout_report(protocol, bank)
        on_disk = load(os.path.join(RESULTS, "holdout-report.json"))
        self.assertEqual(canonical_digest(fresh), canonical_digest(on_disk))

    def test_result_writes_are_atomic_for_concurrent_readers(self):
        tmp = tempfile.mkdtemp(prefix="taste-judge-atomic-")
        try:
            path = os.path.join(tmp, "out.json")
            arena.write_json(path, {"a": 1})
            first_inode = os.stat(path).st_ino
            arena.write_json(path, {"a": 2})
            self.assertEqual(load(path), {"a": 2})
            self.assertNotEqual(os.stat(path).st_ino, first_inode)
            # A reader that opens while a rewrite is happening sees either the old or the new
            # complete document: os.replace swaps a fully written temp file in, never a truncation.
            seen = set()
            for index in range(40):
                arena.write_json(path, {"a": index, "pad": "x" * 5000})
                seen.add(json.dumps(load(path), sort_keys=True))
            self.assertEqual(len(seen), 40)
            leftovers = [name for name in os.listdir(tmp) if name != "out.json"]
            self.assertEqual(leftovers, [], "temp files left behind: %r" % (leftovers,))
        finally:
            shutil.rmtree(tmp)

    def test_cli_run_freeze_refuses_and_report_commands(self):
        env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
        run = subprocess.run([PYTHON, "-B", CLI, "run", "--judge", "honest_oracle", "--split", "holdout"],
                             capture_output=True, text=True, env=env, cwd=REPO)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("status=qualified", run.stdout)
        run = subprocess.run([PYTHON, "-B", CLI, "run", "--judge", "constant_left", "--split", "holdout"],
                             capture_output=True, text=True, env=env, cwd=REPO)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("status=disqualified", run.stdout)
        # Freezing the existing bank refuses to overwrite.
        freeze = subprocess.run([PYTHON, "-B", CLI, "freeze"], capture_output=True, text=True,
                                env=env, cwd=REPO)
        self.assertEqual(freeze.returncode, 1)
        self.assertIn("not ok - bank_exists", freeze.stdout)
        # Unknown judge is a named refusal.
        bad = subprocess.run([PYTHON, "-B", CLI, "run", "--judge", "nobody"],
                             capture_output=True, text=True, env=env, cwd=REPO)
        self.assertEqual(bad.returncode, 1)
        self.assertIn("not ok - unknown_judge", bad.stdout)

    def test_no_network_or_model_client_is_imported(self):
        forbidden = {"urllib", "urllib2", "urllib3", "socket", "http", "httplib", "requests",
                     "httpx", "aiohttp", "ftplib", "smtplib", "telnetlib", "websocket", "websockets",
                     "anthropic", "openai"}
        sources = []
        for dirpath, dirnames, filenames in os.walk(ROOT):
            dirnames[:] = [d for d in dirnames if d not in ("__pycache__", "results")]
            for filename in filenames:
                if filename.endswith(".py"):
                    sources.append(os.path.join(dirpath, filename))
        self.assertGreaterEqual(len(sources), 6)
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
        # The judge modules import only stdlib and their own package.
        for module in (arena, judges, calibrate):
            source = open(module.__file__, encoding="utf-8").read()
            for client in ("urlopen", "socket.", "requests.", "anthropic", "openai."):
                self.assertNotIn(client, source, module.__file__)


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
    print("taste judge tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
