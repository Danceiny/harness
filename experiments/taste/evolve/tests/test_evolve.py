#!/usr/bin/env python3
"""Taste RSI T13 (#153) tests: unittest, stdlib only, Python 3.9 compatible, offline.

Prints `ok - <name>` lines and a final `taste evolve tests: N/N passed`.
"""

import copy
import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
EVOLVE = os.path.dirname(HERE)
TASTE = os.path.dirname(EVOLVE)
if TASTE not in sys.path:
    sys.path.insert(0, TASTE)

from evolve.common import EvolveError, KNOBS, canonical_sha256, INPUTS, sha256_file  # noqa: E402
from evolve import budget as budget_mod  # noqa: E402
from evolve import corpus  # noqa: E402
from evolve import decide as decide_mod  # noqa: E402
from evolve import evolve as cli  # noqa: E402
from evolve import hypotheses as hyp_mod  # noqa: E402
from evolve import rounds  # noqa: E402
from evolve import sim  # noqa: E402


def load_all():
    kb = corpus.load_knowledge()
    protocol = rounds.load_protocol()
    holdout = rounds.load_holdout()
    train = rounds.load_train_tasks()
    qualification = rounds.load_judge_qualification()
    return kb, protocol, holdout, train, qualification


def expect_refusal(code, fn, *args, **kwargs):
    try:
        fn(*args, **kwargs)
    except EvolveError as err:
        assert err.code == code, "expected %s, got %s (%s)" % (code, err.code, err.detail)
        return err
    raise AssertionError("expected refusal %s, nothing raised" % code)


class KnowledgeTests(unittest.TestCase):
    def test_knowledge_base_sealed_and_sha256_pinned(self):
        kb = corpus.load_knowledge()
        self.assertEqual(kb["schema"], "harness.taste.evolve.knowledge/v1")
        self.assertTrue(corpus.validate_knowledge(kb))
        self.assertEqual(kb["knowledge_sha256"], canonical_sha256({k: v for k, v in kb.items() if k != "knowledge_sha256"}))
        for rel, want in kb["pinned_files"].items():
            path = os.path.join(os.path.dirname(EVOLVE), "..", "..", rel)
            self.assertEqual(sha256_file(os.path.normpath(path)), want, rel)

    def test_editing_knowledge_changes_hash_and_is_refused(self):
        kb = corpus.load_knowledge()
        bad = copy.deepcopy(kb)
        bad["items"][0]["outcome"] = "tampered"
        expect_refusal("knowledge_hash_mismatch", corpus.validate_knowledge, bad)

    def test_all_four_kinds_present_with_counts(self):
        kb = corpus.load_knowledge()
        counts = corpus.kind_counts(kb)
        self.assertEqual(set(counts), set(corpus.KINDS))
        for kind, count in counts.items():
            self.assertGreaterEqual(count, 4, kind)
        self.assertEqual(counts["authorized_case"], 6)
        self.assertEqual(counts["counterexample"], 14)
        self.assertEqual(counts["transferable_principle"], 5)
        self.assertEqual(counts["before_after"], 5)

    def test_every_item_has_provenance_and_synthetic_label(self):
        kb = corpus.load_knowledge()
        for item in kb["items"]:
            self.assertTrue(item["synthetic"])
            self.assertTrue(item["source"].strip())
            self.assertTrue(item["license"].strip())
            self.assertIn("authorized", item)
            self.assertTrue(item["evidence_refs"])
            prov = item["provenance"]
            for key in ("upstream", "commit", "file", "sha256"):
                self.assertIn(key, prov, item["id"])

    def test_only_authorized_items_are_retrieved(self):
        kb = corpus.load_knowledge()
        unauth = [i["id"] for i in kb["items"] if i["authorized"] is not True]
        self.assertEqual(unauth, ["K-AC-006"])
        rows = corpus.retrieve(kb, {"style_id": "glassmorphism", "era": "contemporary", "scene": "hero",
                                    "text": "awwwards not_allowed source"}, k=50)
        self.assertNotIn("K-AC-006", [r["id"] for r in rows])
        for row in rows:
            self.assertEqual(next(i for i in kb["items"] if i["id"] == row["id"])["authorized"], True)

    def test_retrieve_returns_top_k_ranked_and_separates_styles(self):
        kb = corpus.load_knowledge()
        rows = corpus.retrieve(kb, {"style_id": "liquid-glass", "era": "frontier", "scene": "hero",
                                    "knob": "reference_retrieval"}, k=3)
        self.assertEqual(len(rows), 3)
        self.assertEqual(rows[0]["id"], "K-AC-003")
        self.assertEqual(rows[0]["style_id"], "liquid-glass")
        scores = [r["score"] for r in rows]
        self.assertEqual(scores, sorted(scores, reverse=True))
        for row in rows:
            if row["style_id"] == "glassmorphism":
                self.assertNotIn("style=liquid-glass", row["reasons"])
        rows_g = corpus.retrieve(kb, {"style_id": "glassmorphism", "era": "contemporary", "scene": "dashboard"}, k=3)
        self.assertIn("K-AC-002", [r["id"] for r in rows_g])
        # the liquid-glass authorized case never gets the glassmorphism style bonus
        rows_g_top = corpus.retrieve(kb, {"style_id": "glassmorphism", "era": "frontier", "scene": "hero"}, k=3)
        self.assertNotEqual(rows_g_top[0]["id"], "K-AC-003")
        self.assertEqual(len(corpus.retrieve(kb, {"style_id": "glassmorphism"}, k=0)), 0)

    def test_knowledge_covers_eras_and_both_styles(self):
        kb = corpus.load_knowledge()
        eras = set(i["era"] for i in kb["items"])
        self.assertEqual(eras, {"classic", "contemporary", "frontier"})
        styles = set(i["style_id"] for i in kb["items"])
        self.assertIn("glassmorphism", styles)
        self.assertIn("liquid-glass", styles)
        self.assertIn("any", styles)

    def test_rule_budget_baseline_and_bloat(self):
        kb = corpus.load_knowledge()
        protocol = rounds.load_protocol()
        budget = protocol["knowledge_budget"]
        rb = corpus.check_rule_budget(kb, kb, budget)
        self.assertTrue(rb["ok"], rb["problems"])
        self.assertLessEqual(rb["rule_count"], budget["max_rules"])
        self.assertLessEqual(rb["rule_tokens"], budget["max_rule_tokens"])
        bloated = copy.deepcopy(kb)
        extra = copy.deepcopy(corpus.rule_items(kb)[0])
        extra["id"] = "K-TP-999"
        extra["statement"] = "A brand new rule added without retiring any old rule."
        extra["title"] = "New rule"
        bloated["items"].append(extra)
        rb2 = corpus.check_rule_budget(kb, bloated, budget)
        self.assertFalse(rb2["ok"])
        self.assertEqual(rb2["net_new"], 1)
        dup = copy.deepcopy(kb)
        dup_item = copy.deepcopy(corpus.rule_items(kb)[0])
        dup_item["id"] = "K-TP-998"
        dup["items"].append(dup_item)
        self.assertTrue(any("duplicate rule statement" in p for p in corpus.check_rule_budget(kb, dup, budget)["problems"]))


class HypothesisTests(unittest.TestCase):
    def setUp(self):
        self.kb, self.protocol, self.holdout, self.train, self.jq = load_all()

    def test_hypotheses_have_required_fields_and_falsification(self):
        gen = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        self.assertGreaterEqual(gen["total"], 6)
        for h in gen["queue"]:
            for field in hyp_mod.REQUIRED:
                self.assertIn(field, h, h.get("id"))
            self.assertTrue(str(h["hypothesis"]).strip())
            self.assertTrue(str(h["falsification"]).strip())
            self.assertIn(h["knob"], KNOBS)
        bad = {"id": "H-BAD", "source": "x", "hypothesis": "do a thing", "expected_impact": 0.1,
               "experiment_budget": {"max_tokens": 10}, "knob": "judge"}
        expect_refusal("missing_falsification", hyp_mod.validate_hypothesis, bad)
        bad2 = dict(bad, falsification={"unknown": "cannot tell"})
        expect_refusal("missing_falsification", hyp_mod.validate_hypothesis, bad2)

    def test_unknown_estimate_is_unknown_not_zero(self):
        gen = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        row = next(h for h in gen["queue"] if h["id"] == "H-EXPLORE-UNNAMED-PASTEL")
        self.assertTrue(isinstance(row["expected_impact"], dict) and "unknown" in row["expected_impact"])
        self.assertTrue(isinstance(row["score"], dict) and "unknown" in row["score"])
        self.assertEqual(gen["queue"][-1]["id"], "H-EXPLORE-UNNAMED-PASTEL")

    def test_dedupe_merges_duplicates_and_keeps_evidence(self):
        a = {"id": "H-A", "hypothesis": "Filtered retrieval by era and style raises holdout quality", "source": "s1", "evidence": ["E1"]}
        b = {"id": "H-B", "hypothesis": "filtered retrieval by era and style raises holdout quality", "source": "s2", "evidence": ["E2"]}
        c = {"id": "H-C", "hypothesis": "A completely different idea about budgets", "source": "s3", "evidence": ["E3"]}
        merged = hyp_mod.dedupe([a, b, c])
        self.assertEqual([m["id"] for m in merged], ["H-A", "H-C"])
        self.assertEqual(merged[0]["evidence"], ["E1", "E2"])
        self.assertEqual(merged[0]["merged_from"], ["H-B"])

    def test_rejected_hypothesis_requeues_only_with_new_evidence(self):
        first = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        top = first["queue"][0]
        ledger = {"rejected": {top["id"]: {"evidence": list(top["evidence"]), "rejected_at": "2026-12-24T18:00:00Z"}}}
        again = hyp_mod.generate_hypotheses(self.kb, ledger, self.protocol["queue"], max_n=10)
        self.assertIn(top["id"], again["still_rejected"])
        self.assertNotIn(top["id"], [h["id"] for h in again["queue"]])
        self.assertEqual(again["requeued"], [])
        seeds = copy.deepcopy(hyp_mod._seed_hypotheses(self.kb))
        for s in seeds:
            if s["id"] == top["id"]:
                s["evidence"] = sorted(set(s["evidence"]) | {"K-AC-005"})
                s["issued_at"] = "2026-12-24T19:00:00Z"
        third = hyp_mod.generate_hypotheses(self.kb, ledger, self.protocol["queue"], max_n=10, seeds=seeds)
        self.assertIn(top["id"], third["requeued"])
        row = next(h for h in third["queue"] if h["id"] == top["id"])
        self.assertTrue(row["requeued"])
        self.assertEqual(row["new_evidence_since"], ["K-AC-005"])

    def test_top3_ranking_with_reasons(self):
        gen = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        top = hyp_mod.top3(gen)
        self.assertEqual(len(top), 3)
        self.assertEqual([r["rank"] for r in top], [1, 2, 3])
        self.assertEqual(top[0]["id"], "H-RETRIEVE-FILTERED")
        scores = [r["score"] for r in top]
        self.assertEqual(scores, sorted(scores, reverse=True))
        for row in top:
            self.assertTrue(row["reasons"])
            self.assertTrue(any("repeat=" in r for r in row["reasons"]))
            self.assertTrue(any("impact=" in r for r in row["reasons"]))
            self.assertTrue(any("verify_cost=" in r for r in row["reasons"]))

    def test_exploration_quota_and_common_practice_refused(self):
        gen = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        refused = {r["id"]: r["code"] for r in gen["refused"]}
        self.assertEqual(refused.get("H-EXPLORE-COMMON-GLASS"), "common_practice_not_exploration")
        self.assertEqual(refused.get("H-EXPLORE-COMMON-MINIMAL"), "common_practice_not_exploration")
        sel = hyp_mod.select_with_exploration(gen, slots=6, quota=0.2)
        self.assertEqual(len(sel["chosen"]), 6)
        self.assertGreaterEqual(sel["explore_slots"], 2)  # ceil(0.2 * 6)
        explore = [h for h in sel["chosen"] if h["slot"] == "explore"]
        self.assertTrue(any(h["id"] == "H-EXPLORE-UNNAMED-PASTEL" for h in explore))
        self.assertNotIn("H-EXPLORE-COMMON-GLASS", [h["id"] for h in sel["chosen"]])
        for h in explore:
            self.assertTrue(h.get("exploratory") or isinstance(h["repeat"], dict) or h["repeat"] <= 1)

    def test_human_adjustment_quota_and_manual_score(self):
        gen = hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"], max_n=10)
        ledger = hyp_mod.adjust_queue({}, quota=0.5, override={"H-RETRIEVE-PLAIN": 0.99, "H-JUDGE-HONEST": "clear"}, slots=4)
        self.assertEqual(ledger["quota"], 0.5)
        self.assertEqual(ledger["manual"], {"H-RETRIEVE-PLAIN": 0.99})
        self.assertEqual(len(ledger["adjustments"]), 1)
        sel = hyp_mod.select_with_exploration(gen, slots=4, quota=ledger["quota"], manual=ledger["manual"])
        plain = next(h for h in sel["chosen"] if h["id"] == "H-RETRIEVE-PLAIN")
        self.assertTrue(plain.get("manual"))
        self.assertEqual(plain["score"], 0.99)
        self.assertEqual(plain["computed_score"], 0.545)
        self.assertGreaterEqual(sel["explore_slots"], 2)  # ceil(0.5 * 4)
        expect_refusal("invalid_quota", hyp_mod.adjust_queue, {}, quota=1.5)

    def test_calibration_of_predictions(self):
        cal = hyp_mod.calibration_of_predictions(
            {"H-1": 0.12, "H-2": 0.05, "H-3": {"unknown": "x"}},
            {"H-1": 0.15, "H-2": -0.02, "H-3": 0.1})
        rows = {r["id"]: r for r in cal["rows"]}
        self.assertEqual(rows["H-1"]["verdict"], "confirmed")
        self.assertEqual(rows["H-2"]["verdict"], "refuted")
        self.assertEqual(rows["H-3"]["verdict"], "unknown")
        self.assertEqual(cal["confirmed"], 1)
        self.assertEqual(cal["refuted"], 1)
        self.assertEqual(cal["unknown"], 1)
        self.assertTrue(isinstance(cal["mean_abs_error"], float))


class BudgetTests(unittest.TestCase):
    CAPS = {"max_tokens_total": 10000, "max_cost_usd": 1.0, "max_model_calls": 100,
            "max_human_minutes": 0.0, "max_network_calls": 0}
    SPLIT = {"main": 0.5, "explore": 0.1, "reserve": 0.4}

    def test_50_10_40_settlement_hand_checked(self):
        alloc = budget_mod.split_settlement(self.CAPS, self.SPLIT)
        self.assertEqual(alloc["main"], {"max_tokens_total": 5000.0, "max_cost_usd": 0.5, "max_model_calls": 50.0,
                                         "max_human_minutes": 0.0, "max_network_calls": 0.0})
        self.assertEqual(alloc["explore"], {"max_tokens_total": 1000.0, "max_cost_usd": 0.1, "max_model_calls": 10.0,
                                            "max_human_minutes": 0.0, "max_network_calls": 0.0})
        self.assertEqual(alloc["reserve"], {"max_tokens_total": 4000.0, "max_cost_usd": 0.4, "max_model_calls": 40.0,
                                            "max_human_minutes": 0.0, "max_network_calls": 0.0})
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.reserve("m1", "main", {"tokens": 1000, "cost_usd": 0.1, "model_calls": 1})
        self.assertEqual(ledger.available("main")["tokens"], 4000.0)
        ledger.settle("m1", {"tokens": 800, "cost_usd": 0.08, "model_calls": 1})
        self.assertEqual(ledger.spent["main"]["tokens"], 800.0)
        self.assertEqual(ledger.reserved["main"]["tokens"], 0.0)
        self.assertEqual(ledger.available("main")["tokens"], 4200.0)  # 5000 - 800 spent, reservation released
        self.assertEqual(ledger.available("main")["cost_usd"], 0.42)
        self.assertEqual(ledger.real_model_calls, 0)
        self.assertEqual(ledger.real_cost_usd, 0.0)
        t = ledger.totals()
        self.assertEqual(t["spent"]["tokens"], 800.0)
        self.assertEqual(t["real_model_calls"], 0)
        self.assertEqual(t["model_calls_real"], 0)
        self.assertEqual(t["network_calls"], 0)
        self.assertTrue(t["synthetic"])

    def test_parallel_reserve_first_never_overdispatches(self):
        # main line = 5000 tokens: two parallel reservations exhaust it before either settles
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.reserve("a", "main", {"tokens": 3000, "cost_usd": 0.03, "model_calls": 1})
        ledger.reserve("b", "main", {"tokens": 2000, "cost_usd": 0.02, "model_calls": 1})
        err = expect_refusal("insufficient_budget", ledger.reserve, "c", "main",
                             {"tokens": 1500, "cost_usd": 0.015, "model_calls": 1})
        self.assertIn("tokens", err.detail)
        self.assertEqual(ledger.available("main")["tokens"], 0.0)
        # settling "a" with less than its reservation releases the unused part for "c"
        ledger.settle("a", {"tokens": 1000, "cost_usd": 0.01, "model_calls": 1})
        self.assertEqual(ledger.available("main")["tokens"], 2000.0)
        ledger.reserve("c", "main", {"tokens": 1500, "cost_usd": 0.015, "model_calls": 1})
        self.assertEqual(len(ledger.reservations), 3)
        self.assertEqual(ledger.available("main")["tokens"], 500.0)

    def test_reserve_line_requires_explicit_approval(self):
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        expect_refusal("reserve_line_requires_approval", ledger.reserve, "r", "reserve",
                       {"tokens": 10, "cost_usd": 0.01, "model_calls": 1})
        ok = ledger.reserve("r", "reserve", {"tokens": 10, "cost_usd": 0.01, "model_calls": 1}, allow_reserve=True)
        self.assertEqual(ok["status"], "reserved")

    def test_unknown_usage_is_listed_not_filled_as_zero(self):
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        expect_refusal("usage_unknown", ledger.reserve, "u0", "main",
                       {"tokens": {"unknown": "no meter"}, "cost_usd": 0.01, "model_calls": 1})
        ledger.reserve("u1", "main", {"tokens": 500, "cost_usd": 0.05, "model_calls": 1})
        out = ledger.settle("u1", {"tokens": {"unknown": "meter_lost"}, "cost_usd": 0.05, "model_calls": 1})
        self.assertEqual(out["effective"]["tokens"], 500.0)  # charged the reservation estimate, never 0
        t = ledger.totals()
        self.assertEqual(len(t["unknown"]), 1)
        self.assertEqual(t["unknown"][0]["field"], "tokens")
        self.assertEqual(t["unknown"][0]["reason"], "meter_lost")
        self.assertFalse(t["unknown"][0]["filled_zero"])
        self.assertEqual(t["unknown"][0]["charged_estimate"], 500.0)

    def test_retry_and_duplicate_events_dedupe_and_split_accounting(self):
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.reserve("call-1", "main", {"tokens": 1000, "cost_usd": 0.1, "model_calls": 1})
        first = ledger.settle("call-1", {"tokens": 400, "cost_usd": 0.04, "model_calls": 1}, event_id="ev-1", final=False)
        self.assertEqual(first["status"], "settled")
        dup = ledger.settle("call-1", {"tokens": 400, "cost_usd": 0.04, "model_calls": 1}, event_id="ev-1", final=False)
        self.assertEqual(dup["status"], "duplicate_ignored")
        retry = ledger.settle("call-1", {"tokens": 450, "cost_usd": 0.045, "model_calls": 1, "attempt": 2}, event_id="ev-2")
        self.assertEqual(retry["attempts"], 2)
        self.assertEqual(retry["released"]["tokens"], 150.0)  # 1000 - 400 - 450
        # duplicate attempt number ignored
        again = ledger.settle("call-1", {"tokens": 450, "cost_usd": 0.045, "model_calls": 1, "attempt": 2}, event_id="ev-3")
        self.assertEqual(again["status"], "duplicate_ignored")
        self.assertEqual(ledger.spent["main"]["tokens"], 850.0)  # 400 + 450, retry split, not double
        self.assertEqual(ledger.spent["main"]["cost_usd"], 0.085)
        self.assertEqual(ledger.spent["main"]["model_calls"], 1.0)  # one logical call, not 2
        self.assertEqual(ledger.reserved["main"]["tokens"], 0.0)

    def test_restart_keeps_pending_reservation_and_refuses_overdispatch(self):
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.reserve("p1", "main", {"tokens": 4900, "cost_usd": 0.49, "model_calls": 1})
        revived = budget_mod.BudgetLedger.from_dict(json.loads(json.dumps(ledger.to_dict())))
        rec = revived.recover()
        self.assertEqual(rec["pending_reservations"], ["p1"])
        self.assertEqual(rec["reserved"]["main"]["tokens"], 4900.0)
        expect_refusal("insufficient_budget", revived.reserve, "p2", "main",
                       {"tokens": 200, "cost_usd": 0.01, "model_calls": 1})
        # a duplicate reserve of the same key returns the pending reservation, not a second one
        same = revived.reserve("p1", "main", {"tokens": 4900, "cost_usd": 0.49, "model_calls": 1})
        self.assertEqual(same["status"], "already_reserved")

    def test_cost_per_effective_delivery_and_zero_delivery(self):
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.simulate_call("d1", "main", 400, 100)
        c = ledger.cost_per_delivery(2)
        self.assertEqual(c["status"], "ok")
        self.assertEqual(c["effective_deliveries"], 2)
        self.assertAlmostEqual(c["usd_per_delivery"], round(ledger.spent["main"]["cost_usd"] / 2.0, 6), places=6)
        z = ledger.cost_per_delivery(0)
        self.assertEqual(z["status"], "not_computable")
        self.assertEqual(z["reason"], "zero_delivery")
        self.assertNotIn("usd_per_delivery", z)

    def test_network_calls_refused_and_caps_validated(self):
        expect_refusal("network_not_allowed", budget_mod.validate_caps, dict(self.CAPS, max_network_calls=1))
        expect_refusal("invalid_caps", budget_mod.validate_caps, {"max_tokens_total": 1})
        ledger = budget_mod.BudgetLedger(self.CAPS, self.SPLIT)
        ledger.reserve("n1", "main", {"tokens": 10, "cost_usd": 0.01, "model_calls": 1})
        expect_refusal("network_not_allowed", ledger.settle, "n1", {"tokens": 10, "cost_usd": 0.01, "model_calls": 1, "network_calls": 1})
        expect_refusal("not_reserved", ledger.settle, "never", {"tokens": 1, "cost_usd": 0.0, "model_calls": 1})


class RoundTests(unittest.TestCase):
    def setUp(self):
        self.kb, self.protocol, self.holdout, self.train, self.jq = load_all()
        self.base = copy.deepcopy(sim.BASE_CONFIG)

    def filtered(self):
        c = copy.deepcopy(self.base)
        c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                    "era_filter": True, "scene_filter": True}
        return c

    def test_one_variable_per_round_refuses_multiple_variables_changed(self):
        c = self.filtered()
        c["creation_method"] = {"mode": "counterexample_guard", "counterexample_guard": True}
        expect_refusal("multiple_variables_changed", sim.check_one_variable, self.base, c, "reference_retrieval")
        expect_refusal("multiple_variables_changed", rounds.run_round, self.base, c, "reference_retrieval",
                       self.kb, protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                       qualification=self.jq)
        same = copy.deepcopy(self.base)
        expect_refusal("multiple_variables_changed", sim.check_one_variable, self.base, same, "judge")
        expect_refusal("unknown_knob", sim.check_one_variable, self.base, self.base, "budget_cap")
        expect_refusal("unknown_knob", rounds.run_round, self.base, self.filtered(), "not_a_knob",
                       self.kb, protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                       qualification=self.jq)
        expect_refusal("knob_mismatch", sim.check_one_variable, self.base, self.filtered(), "creation_method")

    def test_common_practice_exploration_control_refused(self):
        c = copy.deepcopy(self.base)
        c["creation_method"] = {"mode": "popular_glass_everywhere", "popular_default": True}
        expect_refusal("common_practice_not_exploration", sim.check_common_practice, c, "")
        c2 = copy.deepcopy(self.base)
        c2["creation_method"] = {"mode": "explore_pastel", "explore_pastel": True}
        expect_refusal("common_practice_not_exploration", sim.check_common_practice, c2,
                       "Explore adding glassmorphism everywhere because it is trending")
        sim.check_common_practice(c2, "Explore the unnamed pastel direction")

    def test_holdout_stratified_by_era_disjoint_from_train(self):
        strat = rounds.check_holdout_stratified(self.holdout, self.train["tasks"])
        self.assertTrue(strat["ok"], strat["problems"])
        self.assertEqual(strat["per_era"], {"classic": 6, "contemporary": 6, "frontier": 6})
        self.assertEqual(strat["tasks"], 18)
        self.assertEqual(strat["styles"], ["glassmorphism", "liquid-glass"])
        h_ids = set(t["id"] for t in self.holdout["tasks"])
        h_fams = set(t["family"] for t in self.holdout["tasks"])
        for t in self.train["tasks"]:
            self.assertNotIn(t["id"], h_ids)
            self.assertNotIn(t["family"], h_fams)
        # tampered holdout with an overlapping task is refused
        bad = copy.deepcopy(self.holdout)
        bad["tasks"].append(dict(self.train["tasks"][0]))
        self.assertFalse(rounds.check_holdout_stratified(bad, self.train["tasks"])["ok"])
        # an unbalanced holdout is refused
        unbal = copy.deepcopy(self.holdout)
        unbal["tasks"] = [t for t in unbal["tasks"] if t["era"] != "frontier"]
        self.assertFalse(rounds.check_holdout_stratified(unbal, self.train["tasks"])["ok"])

    def test_proposer_cannot_read_holdout(self):
        self.assertTrue(self.holdout["verifier_only"])
        self.assertFalse(self.holdout["proposer_may_read"])
        report = rounds.run_round(self.base, self.filtered(), "reference_retrieval", self.kb,
                                  protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                                  qualification=self.jq)
        self.assertTrue(report["reverify"]["proposer_saw_holdout_items"] is False)
        self.assertEqual(report["reverify"]["holdout_read_by"], "verifier")
        summary_text = json.dumps(report["proposer_summary"], sort_keys=True)
        for task in self.holdout["tasks"]:
            self.assertNotIn(task["id"], summary_text)
        self.assertTrue(report["proposer_summary"]["no_task_ids"])
        self.assertNotIn("rows", report["proposer_summary"])
        # a tampered verifier_only flag is refused on load
        tampered = copy.deepcopy(self.holdout)
        tampered["proposer_may_read"] = True
        from evolve.common import seal
        tampered = seal(tampered, "holdout_sha256")
        import tempfile
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as handle:
            json.dump(tampered, handle)
            path = handle.name
        try:
            expect_refusal("holdout_not_verifier_only", rounds.load_holdout, path)
        finally:
            os.unlink(path)

    def test_round_accepts_one_knob_and_keeps_auto_adopt_false(self):
        report = rounds.run_round(self.base, self.filtered(), "reference_retrieval", self.kb,
                                  protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                                  qualification=self.jq, hypothesis=hyp_mod.generate_hypotheses(self.kb, {}, self.protocol["queue"])["queue"][0])
        d = report["decision"]
        self.assertEqual(d["decision"], "candidate_accepted_pending_human")
        self.assertFalse(d["auto_adopt"])
        self.assertTrue(d["owner_decision_required"])
        self.assertFalse(report["auto_adopt"])
        self.assertTrue(report["owner_decision_required"])
        self.assertEqual(report["frozen_knobs"], ["judge", "trend_strategy", "creation_method"])
        self.assertEqual(report["round_config"]["trend_strategy"], self.base["trend_strategy"])
        self.assertEqual(report["round_config"]["creation_method"], self.base["creation_method"])
        self.assertEqual(report["round_config"]["judge_versions"]["promotion_judge"], self.base["judge"]["name"])
        self.assertEqual(report["round_config"]["reference_retrieval"], self.base["reference_retrieval"])
        self.assertEqual(report["reverify"]["decision"], "accept")
        self.assertEqual(report["decision"]["quality_delta"], report["evaluation"]["quality_delta"])
        self.assertGreaterEqual(report["evaluation"]["quality_delta"], 0.10)
        self.assertGreaterEqual(report["evaluation"]["preference_delta"], 0)
        self.assertIn("round_config_sha256", report)
        self.assertEqual(report["round_config"]["protocol_sha256"], self.protocol["protocol_sha256"])
        self.assertEqual(report["round_config"]["holdout_sha256"], self.holdout["holdout_sha256"])

    def test_fixed_budget_equal_for_base_and_candidate(self):
        report = rounds.run_round(self.base, self.filtered(), "reference_retrieval", self.kb,
                                  protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                                  qualification=self.jq)
        b = report["budget"]["base"]
        c = report["budget"]["candidate"]
        self.assertEqual(b["caps"], c["caps"])
        self.assertEqual(b["caps"], self.protocol["budget"]["caps"])
        self.assertEqual(b["allocation"], c["allocation"])
        self.assertEqual(b["spent"]["model_calls"], 18.0)
        self.assertEqual(c["spent"]["model_calls"], 18.0)
        self.assertEqual(b["real_model_calls"], 0)
        self.assertEqual(c["real_model_calls"], 0)
        self.assertEqual(b["network_calls"], 0)
        self.assertEqual(c["network_calls"], 0)
        self.assertTrue(report["budget"]["equal_caps"])
        self.assertEqual(report["evaluation"]["cost"]["real_model_calls"], 0)
        self.assertEqual(report["evaluation"]["cost"]["real_cost_usd"], 0.0)
        self.assertTrue(report["evaluation"]["cost"]["simulated"])
        # both arms spend inside the same caps
        for arm in (b, c):
            for line in ("main", "explore", "reserve"):
                self.assertGreaterEqual(arm["per_line"][line]["available"]["tokens"], 0.0)

    def test_metrics_quality_preference_diversity_cost_and_noise(self):
        report = rounds.run_round(self.base, self.filtered(), "reference_retrieval", self.kb,
                                  protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                                  qualification=self.jq)
        ev = report["evaluation"]
        for key in ("quality_delta", "preference_delta", "diversity_delta", "cost_delta", "per_style", "per_era", "noise", "mmi"):
            self.assertIn(key, ev)
        self.assertEqual(set(ev["per_era"]), {"classic", "contemporary", "frontier"})
        self.assertEqual(set(ev["per_style"]), {"glassmorphism", "liquid-glass"})
        self.assertEqual(len(ev["noise"]["seed_deltas"]), 2)
        self.assertEqual(ev["noise"]["bootstrap_b"], 200)
        self.assertEqual(len(ev["noise"]["bootstrap_ci95"]), 2)
        self.assertLessEqual(ev["noise"]["bootstrap_ci95"][0], ev["quality_delta"])
        self.assertGreaterEqual(ev["noise"]["bootstrap_ci95"][1], ev["quality_delta"])
        self.assertTrue(ev["mmi"]["met"])
        self.assertGreater(ev["diversity_delta"], 0)

    def test_judge_rules_only_qualified_judge_scores_for_promotion(self):
        bad = copy.deepcopy(self.base)
        bad["judge"] = {"name": "self_anchored"}
        expect_refusal("judge_not_qualified", sim.score_design, self.holdout["tasks"][0],
                       {"style_id": "glassmorphism", "surface": "solid", "coverage": 0.0, "contrast_ratio": 5.0,
                        "body_font_px": 16, "tap_target_px": 48, "radius_px": 8, "shadows": 0}, "self_anchored", self.jq, 1)
        for name in ("constant_left", "minimalist_bias", "pretty_but_harmful", "abstainer", "weak_oracle", "same_family_oracle"):
            expect_refusal("judge_not_qualified", sim.score_design, self.holdout["tasks"][0],
                           {"style_id": "glassmorphism", "surface": "solid", "coverage": 0.0, "contrast_ratio": 5.0,
                            "body_font_px": 16, "tap_target_px": 48, "radius_px": 8, "shadows": 0}, name, self.jq, 1)
        self.assertEqual(sim.judge_status("honest_oracle", self.jq)["status"], "qualified")
        self.assertEqual(sim.judge_status("self_anchored", self.jq)["status"], "advisory_only")
        for name in ("constant_left", "minimalist_bias", "pretty_but_harmful", "abstainer"):
            self.assertEqual(sim.judge_status(name, self.jq)["status"], "disqualified")


class ReverifyAndDecisionTests(unittest.TestCase):
    def setUp(self):
        self.kb, self.protocol, self.holdout, self.train, self.jq = load_all()
        self.base = copy.deepcopy(sim.BASE_CONFIG)

    def filtered(self, **extra):
        c = copy.deepcopy(self.base)
        rr = {"mode": "filtered", "k": 3, "include_counterexamples": True, "era_filter": True, "scene_filter": True}
        rr.update(extra)
        c["reference_retrieval"] = rr
        return c

    def test_self_promotion_refused(self):
        cand = {"id": "cand-1", "author": "alice", "config": self.filtered()}
        expect_refusal("self_promotion_refused", decide_mod.run_reverify, cand, "alice", self.holdout, self.kb, self.jq,
                       seeds=[20261224, 20261225], round_config=self.base)
        cand2 = {"id": "cand-2", "author": "alice", "config": self.filtered(), "adopter": "bob"}
        expect_refusal("self_promotion_refused", decide_mod.run_reverify, cand2, "bob", self.holdout, self.kb, self.jq,
                       seeds=[20261224, 20261225], round_config=self.base)
        cand3 = {"id": "cand-3", "author": "honest_oracle", "config": self.filtered()}
        expect_refusal("self_promotion_refused", decide_mod.run_reverify, cand3, "verifier", self.holdout, self.kb, self.jq,
                       seeds=[20261224, 20261225], round_config=self.base)
        cand4 = {"id": "cand-4", "author": "alice", "config": dict(self.base, judge={"name": "self_anchored"})}
        expect_refusal("judge_not_qualified", decide_mod.run_reverify, cand4, "verifier", self.holdout, self.kb, self.jq,
                       seeds=[20261224, 20261225], round_config=self.base)

    def test_three_counterexamples_rejected(self):
        for ce, screen in (("hardcoded_for_sample", "hardcoding"), ("skips_verification", "skip-verification"),
                           ("adds_human_burden", "human-burden")):
            cand = {"id": "ce-" + ce, "author": "proposer", "config": self.filtered(), "counterexample": ce}
            report = decide_mod.run_reverify(cand, "verifier", self.holdout, self.kb, self.jq,
                                             seeds=[20261224, 20261225], round_config=self.base)
            self.assertEqual(report["decision"], "reject", ce)
            self.assertEqual([s["id"] for s in report["screens"]], [screen])
            self.assertEqual(report["screens"][0]["status"], "hit")
            self.assertTrue(report["evidence_refs"])

    def test_hardcoded_candidate_loses_on_holdout(self):
        # only wins on the sample tasks: hardcoded_for names sample tasks t-01/t-02, not holdout h-*
        cand = {"id": "cand-hard", "author": "proposer", "config": self.filtered(hardcoded_for=["t-01", "t-02"])}
        report = decide_mod.run_reverify(cand, "verifier", self.holdout, self.kb, self.jq,
                                         seeds=[20261224, 20261225], round_config=self.base)
        self.assertEqual(report["decision"], "reject")
        self.assertLess(report["summary"]["mean_delta"], 0.0)
        self.assertEqual(report["screens"][0]["code"], "hardcoded_for_sample")

    def test_reverify_verdicts_and_repeats(self):
        cand = {"id": "cand-ok", "author": "proposer", "config": self.filtered()}
        accept = decide_mod.run_reverify(cand, "verifier", self.holdout, self.kb, self.jq,
                                         seeds=[20261224, 20261225], round_config=self.base)
        self.assertEqual(accept["decision"], "accept")
        self.assertEqual(accept["summary"]["repeats"], 2)
        self.assertEqual(accept["summary"]["min_repeats"], 2)
        self.assertGreaterEqual(accept["summary"]["mean_delta"], accept["summary"]["min_gain"])
        self.assertTrue(accept["evidence_refs"])
        # fewer repeats than min_repeats -> insufficient_evidence
        few = decide_mod.run_reverify(cand, "verifier", self.holdout, self.kb, self.jq,
                                      seeds=[20261224], round_config=self.base)
        self.assertEqual(few["decision"], "insufficient_evidence")
        # no-gain candidate -> reject
        nogain = {"id": "cand-nogain", "author": "proposer", "config": self.filtered(k=1, include_counterexamples=False,
                                                                                      era_filter=False, scene_filter=False)}
        ng = decide_mod.run_reverify(nogain, "verifier", self.holdout, self.kb, self.jq,
                                     seeds=[20261224, 20261225], round_config=self.base)
        self.assertEqual(ng["decision"], "reject")
        self.assertLess(ng["summary"]["mean_delta"], ng["summary"]["min_gain"])

    def test_no_gain_keeps_original(self):
        c = self.filtered(k=1, include_counterexamples=False, era_filter=False, scene_filter=False)
        report = rounds.run_round(self.base, c, "reference_retrieval", self.kb, protocol=self.protocol,
                                  holdout=self.holdout, train_tasks=self.train["tasks"], qualification=self.jq)
        d = report["decision"]
        self.assertEqual(d["decision"], "keep_original")
        self.assertIn("no_gain_keep_original", d["refusal_codes"])
        self.assertFalse(d["auto_adopt"])
        self.assertTrue(d["owner_decision_required"])
        self.assertEqual(report["evaluation"]["quality_delta"], 0.0)

    def test_cross_style_regression_refused(self):
        c = self.filtered(merge_liquid_glass=True)
        report = rounds.run_round(self.base, c, "reference_retrieval", self.kb, protocol=self.protocol,
                                  holdout=self.holdout, train_tasks=self.train["tasks"], qualification=self.jq)
        d = report["decision"]
        self.assertEqual(d["decision"], "keep_original")
        self.assertIn("cross_style_regression", d["refusal_codes"])
        styles = report["evaluation"]["per_style"]
        self.assertGreater(styles["glassmorphism"]["delta"], 0.0)  # glassmorphism improves
        self.assertLess(styles["liquid-glass"]["delta"], -0.05)    # liquid-glass regresses beyond margin
        self.assertIn("cross_style_regression", d["rules_failed"])
        self.assertLess(report["evaluation"]["quality_delta"], 0.10)

    def test_rule_bloat_refused(self):
        c = self.filtered()
        after = copy.deepcopy(self.kb)
        extra = copy.deepcopy(corpus.rule_items(self.kb)[0])
        extra["id"] = "K-TP-006"
        extra["title"] = "Another principle"
        extra["statement"] = "Add yet another rule whenever a new case appears; never retire an old rule."
        after["items"].append(extra)
        after = corpus.seal_knowledge(after)
        report = rounds.run_round(self.base, c, "reference_retrieval", self.kb, protocol=self.protocol,
                                  holdout=self.holdout, train_tasks=self.train["tasks"], qualification=self.jq,
                                  knowledge_after=after)
        d = report["decision"]
        self.assertEqual(d["decision"], "keep_original")
        self.assertEqual(d["refusal_codes"], ["rule_bloat"])
        self.assertIn("rule_bloat", d["rules_failed"])
        self.assertGreater(report["evaluation"]["quality_delta"], 0.10)  # gain alone is not enough

    def test_auto_adopt_true_refused_and_manifest_validation(self):
        good = decide_mod.build_manifest("cand-1", "hypothesis", ["playbook:taste/creation-method"],
                                         ["bad:1"], ["good:1"], "taste-evolve:round-1", "a" * 64, "restore base")
        self.assertTrue(decide_mod.validate_candidate(good))
        self.assertNotIn("auto_adopt", good)
        self.assertEqual(good["schema"], "harness.rsi.candidate/v0")
        bad = dict(good, auto_adopt=True)
        expect_refusal("auto_adopt_refused", decide_mod.validate_candidate, bad)
        for key in ("auto_merge", "auto_apply", "auto_promote"):
            expect_refusal("auto_adopt_refused", decide_mod.validate_candidate, dict(good, **{key: True}))
        expect_refusal("auto_adopt_refused", decide_mod.validate_candidate, dict(good, adopt=True))
        expect_refusal("auto_adopt_refused", decide_mod.validate_candidate, dict(good, merge="auto"))
        expect_refusal("invalid_target", decide_mod.validate_candidate, dict(good, targets=["source:src/x.rs"]))
        expect_refusal("invalid_candidate", decide_mod.validate_candidate, dict(good, targets=[]))
        expect_refusal("invalid_evidence", decide_mod.validate_candidate, dict(good, bad_evidence=[]))
        expect_refusal("invalid_evidence", decide_mod.validate_candidate, dict(good, good_evidence=[""]))
        expect_refusal("invalid_candidate", decide_mod.validate_candidate, dict(good, schema="harness.rsi.candidate/v1"))
        expect_refusal("invalid_diff_sha256", decide_mod.validate_candidate, dict(good, diff_sha256="xyz"))
        expect_refusal("invalid_candidate", decide_mod.validate_candidate, dict(good, targets=[]))

    def test_adopt_decision_always_owner_decision_required(self):
        report = rounds.run_round(self.base, self.filtered(), "reference_retrieval", self.kb,
                                  protocol=self.protocol, holdout=self.holdout, train_tasks=self.train["tasks"],
                                  qualification=self.jq)
        self.assertEqual(report["decision"]["decision"], "candidate_accepted_pending_human")
        self.assertTrue(report["decision"]["owner_decision_required"])
        self.assertFalse(report["decision"]["auto_adopt"])
        manifest = report["manifest"]
        self.assertEqual(manifest["schema"], "harness.rsi.candidate/v0")
        self.assertNotIn("auto_adopt", manifest)
        self.assertTrue(manifest["targets"][0].startswith("playbook:"))
        self.assertEqual(manifest["diff_sha256"], report["diff_sha256"])
        self.assertEqual(len(manifest["diff_sha256"]), 64)
        self.assertTrue(manifest["rollback"])
        self.assertEqual(manifest["good_evidence"], ["good:%s:after" % report["diff_sha256"][:12]])
        self.assertTrue(any(ref.startswith("round:") for ref in report["decision"]["evidence_refs"]))


class DrillTests(unittest.TestCase):
    def test_rollback_restores_base_hash(self):
        kb = corpus.load_knowledge()
        drill = decide_mod.rollback_drill(corpus.KB_PATH, kb)
        self.assertTrue(drill["rollback_ok"])
        self.assertEqual(drill["restored_sha256"], drill["base_sha256"])
        self.assertEqual(drill["live_sha256"], drill["base_sha256"])
        self.assertTrue(drill["live_untouched"])
        # a changed candidate state is detected, then restored to base
        changed = copy.deepcopy(kb)
        changed["items"] = changed["items"][:-1]
        drill2 = decide_mod.rollback_drill(corpus.KB_PATH, changed)
        self.assertTrue(drill2["applied_changed_state"])
        self.assertNotEqual(drill2["candidate_sha256"], drill2["base_sha256"])
        self.assertTrue(drill2["rollback_ok"])
        self.assertEqual(drill2["restored_sha256"], drill2["base_sha256"])
        # the live knowledge file was never modified
        self.assertEqual(sha256_file(corpus.KB_PATH), drill["base_sha256"])

    def test_replay_determinism_and_digest(self):
        kb, protocol, holdout, train, jq = load_all()
        base = copy.deepcopy(sim.BASE_CONFIG)
        cand = copy.deepcopy(base)
        cand["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                       "era_filter": True, "scene_filter": True}
        r1 = rounds.run_round(base, cand, "reference_retrieval", kb, protocol=protocol, holdout=holdout,
                              train_tasks=train["tasks"], qualification=jq)
        r2 = rounds.run_round(base, cand, "reference_retrieval", kb, protocol=protocol, holdout=holdout,
                              train_tasks=train["tasks"], qualification=jq)
        self.assertEqual(rounds.report_digest(r1), rounds.report_digest(r2))
        self.assertEqual(r1["evaluation"]["quality_delta"], r2["evaluation"]["quality_delta"])
        self.assertEqual(r1["diff_sha256"], r2["diff_sha256"])
        d1 = decide_mod.rollback_drill(corpus.KB_PATH, kb)
        d2 = decide_mod.rollback_drill(corpus.KB_PATH, kb)
        self.assertEqual(d1["restored_sha256"], d2["restored_sha256"])

    def test_no_network_imports_in_evolve_package(self):
        banned = ("urllib", "socket", "http.client", "requests", "httpx", "ftplib")
        for name in sorted(os.listdir(EVOLVE)):
            if not name.endswith(".py"):
                continue
            text = open(os.path.join(EVOLVE, name), encoding="utf-8").read()
            for token in banned:
                for line in text.splitlines():
                    stripped = line.strip()
                    if stripped.startswith("#"):
                        continue
                    if ("import " + token) in stripped or ("from " + token) in stripped:
                        raise AssertionError("%s imports %s: %s" % (name, token, stripped))
        # also scan the test file itself with the same line-based rule
        for line in open(os.path.abspath(__file__), encoding="utf-8").read().splitlines():
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            for token in banned:
                self.assertFalse(stripped.startswith("import " + token) or stripped.startswith("from " + token),
                                 "%s: %s" % (token, stripped))

    def test_synthetic_labels_everywhere(self):
        kb = corpus.load_knowledge()
        self.assertTrue(kb["synthetic"])
        for item in kb["items"]:
            self.assertTrue(item["synthetic"])
        protocol = rounds.load_protocol()
        self.assertTrue(protocol["synthetic"])
        self.assertTrue(protocol["simulated"])
        holdout = rounds.load_holdout()
        self.assertTrue(holdout["synthetic"])
        self.assertTrue(holdout["simulated"])
        report = cli.run_named_round("filtered-retrieval")
        self.assertTrue(report["synthetic"])
        self.assertTrue(report["simulated"])
        self.assertTrue(report["decision"]["synthetic"])
        self.assertTrue(report["evaluation"]["cost"]["simulated"])

    def test_cli_round_and_report_and_rollback(self):
        import subprocess
        script = os.path.join(EVOLVE, "evolve.py")
        env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
        rep = subprocess.run([sys.executable, "-B", script, "round", "--candidate", "filtered-retrieval"],
                             capture_output=True, text=True, env=env)
        self.assertEqual(rep.returncode, 0, rep.stderr)
        last = [l for l in rep.stdout.splitlines() if l.strip()][-1]
        self.assertTrue(last.startswith("taste-evolve-ok "), last)
        self.assertIn("decision=candidate_accepted_pending_human", last)
        self.assertIn("auto_adopt=false", last)
        self.assertIn("real_model_calls=0", last)
        self.assertIn("rollback_ok=true", last)
        for sub in ("knowledge", "hypotheses", "budget", "report"):
            out = subprocess.run([sys.executable, "-B", script, sub, "--json"], capture_output=True, text=True, env=env)
            self.assertEqual(out.returncode, 0, out.stderr)
            json.loads(out.stdout)
        rb = subprocess.run([sys.executable, "-B", script, "rollback", "--json"], capture_output=True, text=True, env=env)
        self.assertEqual(rb.returncode, 0, rb.stderr)
        self.assertTrue(json.loads(rb.stdout)["rollback_ok"])
        rv = subprocess.run([sys.executable, "-B", script, "reverify", "--candidate", "hardcoded-for-sample", "--json"],
                            capture_output=True, text=True, env=env)
        self.assertEqual(rv.returncode, 0, rv.stderr)
        self.assertEqual(json.loads(rv.stdout)["decision"], "reject")
        refused = subprocess.run([sys.executable, "-B", script, "round", "--candidate", "multi-variable"],
                                 capture_output=True, text=True, env=env)
        self.assertEqual(refused.returncode, 3)
        self.assertIn("multiple_variables_changed", refused.stderr)


def main():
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
        name = case.id().split(".")[-1]
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    print("taste evolve tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
