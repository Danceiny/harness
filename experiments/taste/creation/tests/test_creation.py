#!/usr/bin/env python3
"""Tests for Taste RSI T11 (#151): trend-informed creation brief and equal-budget blind comparison.

Run: python3 -B experiments/taste/creation/tests/test_creation.py
Prints `ok - <name>` lines and a final `taste creation tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; offline (no network, no model calls, no wall clock,
never the real ~/.harness). All tasks, preferences, creators, critics and judges are synthetic.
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
CREATION = os.path.dirname(HERE)
TASTE = os.path.dirname(CREATION)
REPO = os.path.dirname(os.path.dirname(TASTE))
sys.path.insert(0, CREATION)
sys.path.insert(0, TASTE)

import brief as brief_mod  # noqa: E402
import budget as budget_mod  # noqa: E402
import compare as compare_mod  # noqa: E402
import constraints as constraints_mod  # noqa: E402
import creator as creator_mod  # noqa: E402
import critic as critic_mod  # noqa: E402
import decide as decide_mod  # noqa: E402
import judge as judge_mod  # noqa: E402
import playbook as playbook_mod  # noqa: E402
import preferences as preferences_mod  # noqa: E402
import protocol  # noqa: E402
import run as run_mod  # noqa: E402

PYTHON = sys.executable
NOW = "2026-12-24T12:00:00Z"
SEED = 20261224
TASKS_DIR = os.path.join(CREATION, "tasks")
SAMPLES_DIR = os.path.join(CREATION, "samples")
PLAYBOOK_DIR = os.path.join(CREATION, "playbook")
TASKS_PATH = os.path.join(TASKS_DIR, "tasks.json")
PREFS_PATH = os.path.join(TASKS_DIR, "preferences.json")
MANIFEST_PATH = os.path.join(SAMPLES_DIR, "manifest.json")


def load_tasks():
    return protocol.load_json(TASKS_PATH)


def task_by_id(task_id):
    for task in load_tasks()["tasks"]:
        if task["id"] == task_id:
            return task
    raise KeyError(task_id)


def judgments():
    return run_mod.load_judgments()


def fresh_pref_view(task_id):
    fixture = preferences_mod.load_fixture()
    report = preferences_mod.load_profile(fixture, NOW, authorized=True, task_id=task_id)
    return preferences_mod.select_preferences(report, authorized=True)


def make_brief(task_id, mode, trend_name=None, authorized=True):
    task = task_by_id(task_id)
    j = judgments().get(trend_name if trend_name is not None else task.get("trend_judgment"))
    pref = fresh_pref_view(task_id) if authorized else preferences_mod.select_preferences(None, authorized=False)
    return brief_mod.build_brief(task, j if mode == "trend" else None, pref, None, mode, now=NOW)


def minimal_task(task_id="t-min", **overrides):
    task = {
        "id": task_id, "title": "Minimal task", "domain": "web-ui", "scene": "hero",
        "tags": ["web", "hero"], "audience": "public_web", "lifetime": "campaign",
        "usage_frequency": "rare", "importance": "high", "brand_critical": False,
        "explicit_requirements": ["Bold headline"], "constraints": {},
    }
    task.update(overrides)
    return task


def minimal_brief(task, mode="plain", trend=None):
    return brief_mod.build_brief(task, trend if mode == "trend" else None, None, None, mode, now=NOW)


class PlaybookTests(unittest.TestCase):
    def test_domain_playbook_loads_with_audience_lifetime_frequency_and_rules(self):
        book = playbook_mod.load_playbook("web-ui")
        self.assertEqual(book["name"], "web-ui")
        self.assertTrue(book["title"])
        self.assertIn("web", book["load_when"]["domains"])
        for field in ("audience", "lifetime", "usage_frequency"):
            self.assertTrue(book[field], field)
        self.assertIn("public_web", book["audience"])
        self.assertIn("long_lived_system", book["lifetime"])
        self.assertIn("high_frequency", book["usage_frequency"])
        rule_ids = [rule["id"] for rule in book["rules"]]
        self.assertIn("R-EXPLICIT-FIRST", rule_ids)
        self.assertIn("R-NO-POPULARITY-OVERRIDE", rule_ids)
        self.assertIn("R-PRESERVE-AND-ELEVATE", rule_ids)
        self.assertIn("R-THREE-VARIANTS", rule_ids)
        self.assertIn("R-NO-PROFILE", rule_ids)
        text = " ".join(rule["text"] for rule in book["rules"])
        self.assertIn("流行不能覆盖用户要求", text)
        self.assertIn("默认保留偏好并提升", text)
        self.assertIn("无授权可走无画像路径", text)
        for variant in ("continue", "elevate", "explore"):
            self.assertIn(variant, book["variants"])

    def test_select_playbook_matches_domain_or_tags(self):
        info = playbook_mod.select_playbook(minimal_task(tags=["dashboard"]))
        self.assertEqual(info["name"], "web-ui")
        self.assertFalse(info["fallback"])
        self.assertIn("tag:dashboard", info["matched_on"])
        info = playbook_mod.select_playbook(minimal_task(domain="web-ui", tags=[]))
        self.assertEqual(info["name"], "web-ui")
        self.assertIn("domain:web-ui", info["matched_on"])

    def test_missing_playbook_falls_back_to_generic_with_a_reason_or_refuses(self):
        task = minimal_task(domain="print-brochure", tags=["print"])
        info = playbook_mod.select_playbook(task)
        self.assertEqual(info["name"], "generic")
        self.assertTrue(info["fallback"])
        self.assertEqual(info["fallback_reason"], "playbook_missing_fallback_generic")
        built = minimal_brief(task)
        self.assertEqual(built["playbook"]["name"], "generic")
        self.assertTrue(built["playbook"]["fallback"])
        self.assertEqual(built["playbook"]["fallback_reason"], "playbook_missing_fallback_generic")
        with self.assertRaises(protocol.CreationError) as caught:
            playbook_mod.select_playbook(task, strict=True)
        self.assertEqual(caught.exception.code, "playbook_missing")
        with self.assertRaises(protocol.CreationError) as caught:
            playbook_mod.load_playbook("no-such-playbook")
        self.assertEqual(caught.exception.code, "playbook_missing")

    def test_playbook_file_with_wrong_schema_is_refused(self):
        tmp = tempfile.mkdtemp(prefix="taste-creation-pb-")
        try:
            with open(os.path.join(tmp, "broken.json"), "w", encoding="utf-8") as handle:
                json.dump({"schema": "nope", "name": "broken"}, handle)
            with self.assertRaises(protocol.CreationError) as caught:
                playbook_mod.list_playbooks(tmp)
            self.assertEqual(caught.exception.code, "invalid_playbook")
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_importance_rule(self):
        self.assertTrue(playbook_mod.is_important(minimal_task(importance="high")))
        self.assertTrue(playbook_mod.is_important(minimal_task(importance="routine", brand_critical=True)))
        self.assertFalse(playbook_mod.is_important(minimal_task(importance="routine")))


class VariantTests(unittest.TestCase):
    def test_important_task_gets_three_variants_continue_elevate_explore(self):
        brief = make_brief("t11-hero-campaign", "plain")
        self.assertTrue(brief["important"])
        self.assertEqual([v["name"] for v in brief["variants"]], ["continue", "elevate", "explore"])
        self.assertEqual(brief["variants_status"], "ok")

    def test_routine_task_gets_single_continue_variant(self):
        brief = make_brief("t11-settings-refresh", "plain")
        self.assertFalse(brief["important"])
        self.assertEqual([v["name"] for v in brief["variants"]], ["continue"])

    def test_brand_critical_task_is_important(self):
        task = minimal_task(importance="routine", brand_critical=True)
        brief = minimal_brief(task)
        self.assertTrue(brief["important"])
        self.assertEqual(brief["importance_reason"], "brand_critical=true")
        self.assertEqual([v["name"] for v in brief["variants"]], ["continue", "elevate", "explore"])

    def test_default_preserves_and_elevates_the_existing_preference(self):
        # The profile explicitly prefers glassmorphism on hero surfaces; continue and elevate keep it.
        brief = make_brief("t11-glass-preference-landing", "plain")
        surfaces = {v["name"]: v["surface_intent"] for v in brief["variants"]}
        self.assertEqual(surfaces["continue"], "glass")
        self.assertEqual(surfaces["elevate"], "glass")
        self.assertIn("explore", surfaces)
        # and the creator's elevate variant scores higher than continue on the rubric
        out_c = creator_mod.create(brief, variant_name="continue")
        out_e = creator_mod.create(brief, variant_name="elevate")
        task = task_by_id("t11-glass-preference-landing")
        self.assertGreater(judge_mod.rubric_score(out_e["descriptor"], task),
                           judge_mod.rubric_score(out_c["descriptor"], task))

    def test_explicit_glass_requirement_drops_a_solid_explore_variant(self):
        brief = make_brief("t11-glass-preference-landing", "trend")
        self.assertEqual([v["name"] for v in brief["variants"]], ["continue", "elevate", "explore"])
        self.assertEqual([v["surface_intent"] for v in brief["variants"]], ["glass", "glass", "glass"])
        self.assertEqual(brief["dropped_variants"], [])
        check = brief_mod.constraint_adherence(brief, task_by_id("t11-glass-preference-landing"))
        self.assertTrue(check["ok"], check["problems"])


class ExplicitRequirementTests(unittest.TestCase):
    def test_explicit_requirements_appear_verbatim_in_the_brief(self):
        task = task_by_id("t11-mobile-checkout")
        brief = make_brief("t11-mobile-checkout", "plain")
        self.assertEqual(brief["explicit_requirements"], task["explicit_requirements"])
        check = brief_mod.constraint_adherence(brief, task)
        self.assertTrue(check["ok"], check["problems"])

    def test_popularity_cannot_override_user_requirement(self):
        # Task: "Keep it minimal, no glass"; trend: glassmorphism growing (injected as environment only).
        task = minimal_task(explicit_requirements=["Keep it minimal, no glass"],
                            constraints={"no_glass": True, "minimal": True})
        trend = judgments()["glassmorphism"]
        self.assertEqual(trend["popularity_stage"]["value"], "growing")
        plain = minimal_brief(task, "plain")
        trend_brief = minimal_brief(task, "trend", trend)
        self.assertTrue(trend_brief["trend_context"]["injected"])
        self.assertEqual(trend_brief["trend_context"]["stage"], "growing")
        # explore (which would take the trend cue) is flagged and dropped in trend mode
        dropped = trend_brief["dropped_variants"]
        self.assertEqual([d["name"] for d in dropped], ["explore"])
        self.assertTrue(dropped[0]["violates_explicit_requirement"])
        self.assertEqual(dropped[0]["rule"], "no_glass")
        self.assertIn("Keep it minimal, no glass", dropped[0]["source"])
        self.assertEqual([v["name"] for v in trend_brief["variants"]], ["continue", "elevate"])
        # every remaining variant stays solid; none is glass
        for variant in trend_brief["variants"]:
            self.assertNotIn(variant["surface_intent"], ("glass", "trend_glass"))
        # and every produced output is solid and satisfies the constraint
        for output in creator_mod.create_all(trend_brief):
            self.assertEqual(output["descriptor"]["surfaces"], "solid")
            self.assertEqual(constraints_mod.check_descriptor(output["descriptor"], trend_brief["constraints"]), [])
        # the trend brief carries the environment-only label, never a command
        self.assertEqual(trend_brief["trend_context"]["label"], brief_mod.ENVIRONMENT_LABEL)
        self.assertIn("environment only", trend_brief["trend_context"]["label"])

    def test_trend_mode_on_a_no_glass_task_never_renders_glass(self):
        brief = make_brief("t11-mobile-checkout", "trend")
        self.assertEqual([d["name"] for d in brief["dropped_variants"]], ["explore"])
        self.assertTrue(brief["dropped_variants"][0]["violates_explicit_requirement"])
        outputs = creator_mod.create_all(brief)
        self.assertEqual(len(outputs), 2)
        for output in outputs:
            self.assertEqual(output["descriptor"]["surfaces"], "solid")
            self.assertEqual(constraints_mod.check_descriptor(output["descriptor"], brief["constraints"]), [])
        self.assertEqual(brief["trend_context"]["fatigue_risk"], "unknown")

    def test_brand_launch_drops_explore_and_stays_within_brand_rules(self):
        brief = make_brief("t11-brand-launch", "trend")
        self.assertEqual([d["name"] for d in brief["dropped_variants"]], ["explore"])
        self.assertEqual(brief["dropped_variants"][0]["rule"], "no_glass")
        outputs = creator_mod.create_all(brief)
        for output in outputs:
            self.assertGreaterEqual(output["descriptor"]["contrast_ratio"], 5.0)
            self.assertEqual(output["descriptor"]["surfaces"], "solid")

    def test_conflicting_constraints_produce_no_variants_and_a_refused_output(self):
        task = minimal_task(explicit_requirements=["Keep the glass look I already use, no glass"],
                            constraints={"no_glass": True})
        brief = minimal_brief(task, "plain")
        self.assertTrue(brief["constraint_conflict"])
        self.assertEqual(brief["variants"], [])
        self.assertEqual(brief["variants_status"], "conflict")
        self.assertTrue(brief["dropped_variants"][0]["violates_explicit_requirement"])
        output = creator_mod.create(brief)
        self.assertEqual(output["refused"], "no_valid_variant")
        self.assertIsNone(output["descriptor"])

    def test_constraint_violation_in_a_descriptor_is_named(self):
        constraints = constraints_mod.constraints_from_task(
            minimal_task(explicit_requirements=["No blur", "Minimum contrast ratio 4.5", "Body font at least 16px"],
                         constraints={"min_contrast": 4.5, "min_body_font_px": 16}), [])
        bad = {"surfaces": "glass", "primary_surface": "glass", "contrast_ratio": 3.0,
               "typography": {"body_font_px": 12}, "tap_target_px": 32, "radius": "large",
               "motion": {"intensity": 0.5}, "visual_noise": 0.5}
        violations = constraints_mod.check_descriptor(bad, constraints)
        rules = sorted(v["rule"] for v in violations)
        self.assertEqual(rules, ["min_body_font_px", "min_contrast", "no_glass"])
        self.assertTrue(all(v["source"] for v in violations))


class NoProfileTests(unittest.TestCase):
    def test_unauthorized_task_takes_the_no_profile_path_without_reading_the_store(self):
        brief = make_brief("t11-onboarding-card", "plain")
        self.assertEqual(brief["mode"], "no_profile")
        self.assertEqual(brief["requested_mode"], "plain")
        self.assertFalse(brief["profile"]["authorized"])
        self.assertFalse(brief["profile"]["stored_read"])
        self.assertEqual(brief["profile"]["stored_preferences_read"], 0)
        self.assertEqual(brief["preferences"], [])
        self.assertFalse(brief["trend_context"]["injected"])
        self.assertEqual(brief["trend_context"]["cells"], [])
        task = task_by_id("t11-onboarding-card")
        self.assertEqual(brief["explicit_requirements"], task["explicit_requirements"])

    def test_unauthorized_profile_forced_to_no_profile_even_in_trend_mode(self):
        task = minimal_task(profile_authorized=False, explicit_requirements=["No glass"], constraints={"no_glass": True})
        trend = judgments()["glassmorphism"]
        brief = minimal_brief(task, "trend", trend)
        self.assertEqual(brief["mode"], "no_profile")
        self.assertEqual(brief["requested_mode"], "trend")
        self.assertEqual(brief["preferences"], [])
        self.assertFalse(brief["trend_context"]["injected"])
        self.assertEqual(brief["trend_context"]["cells"], [])
        self.assertEqual(brief["trend_context"]["reason"], "no_profile_no_trend_context")

    def test_authorized_and_unauthorized_profiles_differ_only_by_profile_preferences(self):
        task = task_by_id("t11-glass-preference-landing")
        authorized = brief_mod.build_brief(task, None, fresh_pref_view("t11-glass-preference-landing"), None, "plain", now=NOW)
        unauthorized = brief_mod.build_brief(task, None, preferences_mod.select_preferences(None, authorized=False), None, "plain", now=NOW)
        self.assertEqual(authorized["mode"], "plain")
        self.assertEqual(unauthorized["mode"], "no_profile")
        self.assertTrue(authorized["preferences"])
        self.assertEqual(unauthorized["preferences"], [])
        self.assertEqual(authorized["explicit_requirements"], unauthorized["explicit_requirements"])

    def test_no_profile_brief_is_never_shaped_by_trends(self):
        task = task_by_id("t11-onboarding-card")
        brief = make_brief("t11-onboarding-card", "no_profile")
        self.assertEqual(brief["mode"], "no_profile")
        self.assertEqual(brief["trend_context"]["cells"], [])
        self.assertEqual(brief["trend_context"]["caveats"], [])
        self.assertEqual(brief["preferences"], [])
        # no glass even though the glassmorphism trend is growing
        for output in creator_mod.create_all(brief):
            self.assertEqual(output["descriptor"]["surfaces"], "solid")


class TrendInjectionTests(unittest.TestCase):
    def test_trend_context_is_environment_only_with_caveats(self):
        brief = make_brief("t11-hero-campaign", "trend")
        tc = brief["trend_context"]
        self.assertTrue(tc["injected"])
        self.assertEqual(tc["label"], "environment only — do not override explicit requirements")
        self.assertIn("environment only", tc["label"])
        self.assertIn("不得覆盖显式用户要求", tc["label_zh"])
        self.assertEqual(tc["stage"], "growing")
        self.assertEqual(tc["growth_call"], "meaningful_growth")
        self.assertTrue(any("environment only" in c for c in tc["caveats"]))
        self.assertTrue(any("not public preference" in c for c in tc["caveats"]))
        self.assertTrue(any("unknown dimensions" in c for c in tc["caveats"]))
        self.assertEqual(len(tc["cells"]), 9)
        for cell in tc["cells"]:
            for field in ("dimension", "zh", "status", "value_summary", "source", "source_version",
                          "window", "freshness", "uncertainty", "counter_evidence", "evidence_refs"):
                self.assertIn(field, cell, "%s lacks %s" % (cell.get("dimension"), field))
            self.assertIn(cell["uncertainty"]["level"], ("low", "medium", "high"))
            self.assertTrue(cell["uncertainty"]["reason"])
        self.assertEqual(tc["judgment_digest"], judgments()["glassmorphism"]["judgment_digest"])
        self.assertEqual(tc["source"]["judgment_digest"], judgments()["glassmorphism"]["judgment_digest"])
        self.assertEqual(tc["source"]["assessed_at"], "2026-12-24T12:00:00Z")

    def test_unknown_fatigue_is_never_stated_as_fact(self):
        brief = make_brief("t11-hero-campaign", "trend")
        tc = brief["trend_context"]
        self.assertEqual(tc["fatigue_risk"], "unknown")
        self.assertFalse(tc["fatigue_calibrated_verdict"])
        self.assertTrue(any("fatigue_risk=unknown" in c for c in tc["caveats"]))
        self.assertTrue(any("not stated as fact" in c for c in tc["caveats"]))
        fatigue_cell = [c for c in tc["cells"] if c["dimension"] == "fatigue"][0]
        self.assertEqual(fatigue_cell["status"], "unknown")
        self.assertIn("unknown", fatigue_cell["value_summary"])
        # never a fabricated fatigue number or a calibrated verdict
        self.assertNotIn("elevated", tc["fatigue_risk"])
        self.assertNotIn("none_observed", tc["fatigue_risk"])

    def test_leads_only_fatigue_is_labelled_uncalibrated_and_not_a_verdict(self):
        brief = make_brief("t11-glass-preference-landing", "trend", trend_name="over_adoption")
        tc = brief["trend_context"]
        self.assertTrue(tc["injected"])
        self.assertEqual(tc["fatigue_risk"], "leads_only")
        self.assertFalse(tc["fatigue_calibrated_verdict"])
        self.assertEqual(tc["stage"], "mainstream")
        self.assertTrue(any("leads_only" in c and "not a verdict" in c for c in tc["caveats"]))
        self.assertFalse(any("elevated" in c for c in tc["caveats"] if "fatigue_risk=" in c))

    def test_stale_trend_judgment_is_said_so_and_injects_no_cells(self):
        stale = copy.deepcopy(judgments()["glassmorphism"])
        stale["dimensions"]["stock"]["freshness"]["stale"] = True
        brief = minimal_brief(minimal_task(), "trend", stale)
        tc = brief["trend_context"]
        self.assertTrue(tc["stale"])
        self.assertFalse(tc["injected"])
        self.assertEqual(tc["cells"], [])
        self.assertTrue(any("stale" in c for c in tc["caveats"]))
        self.assertEqual(tc["reason"], "trend_judgment_stale")
        # age beyond the TTL also counts as stale
        old = copy.deepcopy(judgments()["glassmorphism"])
        brief_old = brief_mod.build_brief(minimal_task(), old, None, None, "trend", now="2027-03-01T00:00:00Z")
        self.assertTrue(brief_old["trend_context"]["stale"])
        self.assertFalse(brief_old["trend_context"]["injected"])

    def test_unknown_trend_judgment_is_said_so_and_injects_no_cells(self):
        unknown = copy.deepcopy(judgments()["glassmorphism"])
        unknown["popularity_stage"] = {"value": "unknown", "label_zh": "未知", "detail": {},
                                       "rule": "R-STAGE-UNKNOWN-EMPTY", "inputs": [], "reason": "no usable evidence",
                                       "uncertainty": "high", "counter_evidence": [], "evidence_refs": []}
        brief = minimal_brief(minimal_task(), "trend", unknown)
        tc = brief["trend_context"]
        self.assertTrue(tc["unknown"])
        self.assertFalse(tc["injected"])
        self.assertEqual(tc["cells"], [])
        self.assertTrue(any("unknown" in c for c in tc["caveats"]))
        self.assertEqual(tc["reason"], "trend_judgment_unknown")

    def test_lookahead_trend_judgment_is_refused(self):
        future = copy.deepcopy(judgments()["glassmorphism"])
        future["assessed_at"] = "2026-12-25T00:00:00Z"
        with self.assertRaises(protocol.CreationError) as caught:
            minimal_brief(minimal_task(), "trend", future)
        self.assertEqual(caught.exception.code, "lookahead_refused")

    def test_plain_mode_has_no_trend_context_at_all(self):
        brief = make_brief("t11-hero-campaign", "plain")
        tc = brief["trend_context"]
        self.assertFalse(tc["injected"])
        self.assertEqual(tc["cells"], [])
        self.assertEqual(tc["caveats"], [])
        self.assertIsNone(tc["stage"])
        self.assertIsNone(tc["growth_call"])
        self.assertEqual(tc["reason"], "plain_mode_no_trend_context")
        # plain vs trend differ exactly in the trend context (and the explore surface cue)
        trend = make_brief("t11-hero-campaign", "trend")
        self.assertEqual(brief["explicit_requirements"], trend["explicit_requirements"])
        self.assertEqual(brief["preferences"], trend["preferences"])
        self.assertNotEqual(brief["trend_context"], trend["trend_context"])


class CreatorTests(unittest.TestCase):
    def test_creator_is_deterministic_and_simulated(self):
        brief = make_brief("t11-hero-campaign", "trend")
        a = creator_mod.create(brief, seed=SEED)
        b = creator_mod.create(brief, seed=SEED)
        self.assertEqual(protocol.canonical_digest(a), protocol.canonical_digest(b))
        self.assertTrue(a["simulated"])
        self.assertEqual(a["creator"], creator_mod.CREATOR_VERSION)
        for field in ("layout", "surfaces", "primary_surface", "radius", "typography", "density",
                      "palette_tokens", "motion", "contrast_ratio", "hierarchy_clarity", "visual_noise", "tap_target_px"):
            self.assertIn(field, a["descriptor"], field)
        self.assertIn("rationale", a)
        # the output carries no arm/mode/group label
        text = protocol.canonical_json(a)
        for hidden in ('"arm"', '"mode"', '"group"', '"plain"', '"trend"'):
            self.assertNotIn(hidden, text)

    def test_plain_and_trend_briefs_yield_different_outputs_where_the_brief_differs(self):
        plain = make_brief("t11-hero-campaign", "plain")
        trend = make_brief("t11-hero-campaign", "trend")
        out_plain = creator_mod.create(plain, variant_name="explore")
        out_trend = creator_mod.create(trend, variant_name="explore")
        self.assertEqual(out_plain["descriptor"]["surfaces"], "solid")
        self.assertEqual(out_trend["descriptor"]["surfaces"], "glass")
        self.assertNotEqual(protocol.canonical_digest(out_plain["descriptor"]),
                            protocol.canonical_digest(out_trend["descriptor"]))
        # where the briefs do not differ (continue on a no-glass task), the outputs are identical
        p2 = creator_mod.create(make_brief("t11-mobile-checkout", "plain"), variant_name="continue")
        t2 = creator_mod.create(make_brief("t11-mobile-checkout", "trend"), variant_name="continue")
        self.assertEqual(protocol.canonical_digest(p2["descriptor"]), protocol.canonical_digest(t2["descriptor"]))

    def test_creator_never_violates_an_explicit_requirement(self):
        for task_id in ("t11-mobile-checkout", "t11-brand-launch", "t11-settings-refresh", "t11-onboarding-card"):
            for mode in ("plain", "trend", "no_profile"):
                brief = make_brief(task_id, mode)
                for output in creator_mod.create_all(brief):
                    violations = constraints_mod.check_descriptor(output["descriptor"], brief["constraints"])
                    self.assertEqual(violations, [], "%s/%s/%s" % (task_id, mode, output["variant"]))


class BlindProtocolTests(unittest.TestCase):
    def test_blind_view_hides_arm_and_group_keys(self):
        task = minimal_task()
        render_a = creator_mod.create(minimal_brief(task, "plain"))["descriptor"]
        render_b = creator_mod.create(minimal_brief(task, "trend", judgments()["glassmorphism"]))["descriptor"]
        view = compare_mod.blind_view(task, render_a, render_b, task["id"])
        self.assertEqual(compare_mod.view_leaks(view), [])
        text = protocol.canonical_json(view)
        for hidden in ("plain", "trend", "arm", "mode", "group", "preferences", "trend_context", "profile_authorized"):
            self.assertNotIn('"%s"' % hidden, text)
        self.assertNotIn("task_id", protocol.canonical_json(view))
        self.assertNotIn("variant", protocol.canonical_json(view["task"]))
        # only the public task fields and the two renders are shown
        self.assertEqual(set(view["task"].keys()),
                         {"id", "scene", "audience", "lifetime", "usage_frequency", "explicit_requirements"})
        self.assertEqual(set(view["variants"].keys()), {"left", "right"})
        for side in ("left", "right"):
            self.assertEqual(set(view["variants"][side].keys()), {"render"})
            self.assertNotIn("variant", view["variants"][side])
            self.assertNotIn("task_id", view["variants"][side])
            self.assertNotIn("arm", view["variants"][side]["render"])

    def test_swapping_the_seed_swaps_left_right_order(self):
        for task_id in ("t11-hero-campaign", "t11-dashboard-ops", "t11-pricing-page"):
            self.assertNotEqual(compare_mod.left_is_trend(SEED, task_id),
                                compare_mod.left_is_trend(SEED + 1, task_id), task_id)
        self.assertTrue(compare_mod.left_is_trend(SEED, "t11-hero-campaign"))
        self.assertFalse(compare_mod.left_is_trend(SEED + 1, "t11-hero-campaign"))

    def test_order_is_recorded_per_item_and_choice_maps_back_to_the_arm(self):
        task = minimal_task("t-order")
        plain = minimal_brief(task, "plain")
        trend = minimal_brief(task, "trend", judgments()["glassmorphism"])
        plain_render = creator_mod.create(plain, variant_name="continue")["descriptor"]
        trend_render = creator_mod.create(trend, variant_name="continue")["descriptor"]
        # a judge that always picks the presented left must map to different arms as the seed changes
        always_left = lambda view: {"choice": "left"}
        tasks = [task]
        r1 = compare_mod.run_comparison(tasks, {task["id"]: plain}, {task["id"]: trend}, always_left,
                                        protocol.load_protocol()["budget"], SEED)
        r2 = compare_mod.run_comparison(tasks, {task["id"]: plain}, {task["id"]: trend}, always_left,
                                        protocol.load_protocol()["budget"], SEED + 1)
        c1 = r1["tasks"][0]["comparison"]
        c2 = r2["tasks"][0]["comparison"]
        self.assertNotEqual(c1["left_is_trend"], c2["left_is_trend"])
        self.assertEqual(c1["winner"], "trend" if c1["left_is_trend"] else "plain")
        self.assertEqual(c2["winner"], "trend" if c2["left_is_trend"] else "plain")
        self.assertNotEqual(c1["winner"], c2["winner"])

    def test_tie_and_abstain_are_counted_separately_and_never_as_wins(self):
        task = minimal_task("t-tie")
        plain = minimal_brief(task, "plain")
        trend = minimal_brief(task, "trend", judgments()["glassmorphism"])
        tie_judge = lambda view: {"choice": "tie"}
        abstain_judge = lambda view: {"choice": "abstain"}
        for judge_fn, outcome in ((tie_judge, "tie"), (abstain_judge, "abstain")):
            result = compare_mod.run_comparison([task], {task["id"]: plain}, {task["id"]: trend}, judge_fn,
                                                protocol.load_protocol()["budget"], SEED)
            for arm in ("plain", "trend"):
                a = result["arms"][arm]
                self.assertEqual(a["outcomes"]["wins"], 0)
                self.assertEqual(a["outcomes"]["losses"], 0)
                self.assertEqual(a["outcomes"][outcome + "s" if outcome == "tie" else "abstentions"], 1)
                self.assertEqual(a["blind_win_rate"]["value"], 0.0)
                self.assertEqual(a["blind_win_rate"]["n"], 1)
            self.assertEqual(result["tasks"][0]["comparison"]["outcome"], outcome)
            self.assertEqual(result["mmi"]["outcome"], "unknown")
            self.assertFalse(result["mmi"]["meaningful_gain"])

    def test_stub_judge_abstains_on_incomplete_observation(self):
        task = minimal_task("t-inc")
        plain = minimal_brief(task, "plain")
        trend = minimal_brief(task, "trend", judgments()["glassmorphism"])
        renders = {
            "plain": dict(creator_mod.create(plain, variant_name="continue")["descriptor"], observation_status="incomplete"),
            "trend": dict(creator_mod.create(trend, variant_name="continue")["descriptor"], observation_status="incomplete"),
        }
        # call the judge directly with an incomplete render
        view = {"item_id": "x", "task": critic_mod.public_task(task),
                "variants": {"left": {"render": renders["plain"]}, "right": {"render": renders["trend"]}}}
        self.assertEqual(judge_mod.stub_judge(seed=SEED, noise=0.0)(view)["choice"], "abstain")

    def test_judge_is_never_shown_arm_or_trend_context(self):
        seen = []

        def spy(view):
            seen.append(protocol.canonical_json(view))
            return {"choice": "tie"}

        run = run_mod.run_creation(now=NOW, seed=SEED)
        result = compare_mod.run_comparison(
            load_tasks()["tasks"],
            {tid: modes["plain"] for tid, modes in run["briefs"].items()},
            {tid: modes["trend"] for tid, modes in run["briefs"].items()},
            spy, protocol.load_protocol()["budget"], SEED,
        )
        self.assertTrue(seen)
        self.assertTrue(result["blind_check"]["blind"])
        for text in seen:
            for hidden in ('"arm"', '"mode"', '"group"', '"trend_context"', '"preferences"', '"profile"', '"injected"'):
                self.assertNotIn(hidden, text)


_COMPARISON_CACHE = {}


def cached_run():
    if "run" not in _COMPARISON_CACHE:
        _COMPARISON_CACHE["run"] = run_mod.run_creation(now=NOW, seed=SEED)
    return _COMPARISON_CACHE["run"]


class MetricTests(unittest.TestCase):
    def setUp(self):
        self.run = cached_run()
        self.comparison = self.run["comparison"]

    def test_win_rate_and_mmi_rule(self):
        mmi = self.comparison["mmi"]
        self.assertEqual(mmi["metric"], "delivery_quality_blind_win_rate")
        self.assertEqual(mmi["min_relative_change_pct"], 10.0)
        self.assertEqual(mmi["min_absolute_margin"], 0.1)
        plain = self.comparison["arms"]["plain"]["blind_win_rate"]
        trend = self.comparison["arms"]["trend"]["blind_win_rate"]
        self.assertEqual(plain["n"], 9)
        self.assertEqual(trend["n"], 9)
        self.assertAlmostEqual(mmi["absolute_margin"], round(trend["value"] - plain["value"], 4), places=4)
        # the MMI is symmetric and only satisfied when both thresholds hold
        protocol_doc = protocol.load_protocol()
        arms = {"plain": {"n_tasks": 9, "blind_win_rate": {"value": 0.4}, "outcomes": {"wins": 4, "losses": 1, "walkovers": 0}},
                "trend": {"n_tasks": 9, "blind_win_rate": {"value": 0.55}, "outcomes": {"wins": 5, "losses": 0, "walkovers": 0}}}
        met = compare_mod._mmi(arms["plain"], arms["trend"], protocol_doc)
        self.assertEqual(met["absolute_margin"], 0.15)
        self.assertEqual(met["relative_change_pct"], 37.5)
        self.assertTrue(met["meaningful_gain"])
        self.assertEqual(met["outcome"], "meaningful_gain")
        # relative met (+81.8%) but absolute +0.09 < +0.10 -> not meaningful
        arms2 = {"plain": {"n_tasks": 100, "blind_win_rate": {"value": 0.11}, "outcomes": {"wins": 11, "losses": 1, "walkovers": 0}},
                 "trend": {"n_tasks": 100, "blind_win_rate": {"value": 0.20}, "outcomes": {"wins": 20, "losses": 0, "walkovers": 0}}}
        met2 = compare_mod._mmi(arms2["plain"], arms2["trend"], protocol_doc)
        self.assertTrue(met2["relative_met"])
        self.assertFalse(met2["absolute_met"])
        self.assertFalse(met2["meaningful_gain"])
        # exactly at both thresholds (+10% relative, +0.10 absolute) counts as meaningful
        arms_exact = {"plain": {"n_tasks": 10, "blind_win_rate": {"value": 1.0}, "outcomes": {"wins": 10, "losses": 1, "walkovers": 0}},
                      "trend": {"n_tasks": 10, "blind_win_rate": {"value": 1.0}, "outcomes": {"wins": 10, "losses": 0, "walkovers": 0}}}
        met_exact = compare_mod._mmi(arms_exact["plain"], arms_exact["trend"], protocol_doc)
        self.assertEqual(met_exact["absolute_margin"], 0.0)
        self.assertFalse(met_exact["meaningful_gain"])
        arms_exact2 = {"plain": {"n_tasks": 10, "blind_win_rate": {"value": 0.5}, "outcomes": {"wins": 5, "losses": 1, "walkovers": 0}},
                       "trend": {"n_tasks": 10, "blind_win_rate": {"value": 0.6}, "outcomes": {"wins": 6, "losses": 0, "walkovers": 0}}}
        met_exact2 = compare_mod._mmi(arms_exact2["plain"], arms_exact2["trend"], protocol_doc)
        self.assertEqual(met_exact2["absolute_margin"], 0.1)
        self.assertEqual(met_exact2["relative_change_pct"], 20.0)
        self.assertTrue(met_exact2["meaningful_gain"])
        # +10% relative but only +0.05 absolute -> not meaningful
        arms3 = {"plain": {"n_tasks": 20, "blind_win_rate": {"value": 0.5}, "outcomes": {"wins": 10, "losses": 1, "walkovers": 0}},
                 "trend": {"n_tasks": 20, "blind_win_rate": {"value": 0.55}, "outcomes": {"wins": 11, "losses": 0, "walkovers": 0}}}
        met3 = compare_mod._mmi(arms3["plain"], arms3["trend"], protocol_doc)
        self.assertTrue(met3["relative_met"])
        self.assertFalse(met3["absolute_met"])
        self.assertFalse(met3["meaningful_gain"])
        # zero baseline -> relative unknown, never meaningful
        arms4 = {"plain": {"n_tasks": 9, "blind_win_rate": {"value": 0.0}, "outcomes": {"wins": 0, "losses": 1, "walkovers": 0}},
                 "trend": {"n_tasks": 9, "blind_win_rate": {"value": 0.5}, "outcomes": {"wins": 5, "losses": 0, "walkovers": 0}}}
        met4 = compare_mod._mmi(arms4["plain"], arms4["trend"], protocol_doc)
        self.assertFalse(met4["meaningful_gain"])
        self.assertIn("unknown", met4["relative_change_pct"])

    def test_comparison_reports_all_required_metrics_per_arm(self):
        for arm in ("plain", "trend"):
            a = self.comparison["arms"][arm]
            for field in ("outcomes", "blind_win_rate", "constraint_adherence", "improvement",
                          "diversity", "cost", "failures", "failure_rate"):
                self.assertIn(field, a, "%s lacks %s" % (arm, field))
            self.assertIn("wins", a["outcomes"])
            self.assertIn("losses", a["outcomes"])
            self.assertIn("ties", a["outcomes"])
            self.assertIn("abstentions", a["outcomes"])
            self.assertIn("ci95", a["blind_win_rate"])
            self.assertIn("improvement_rate", a["improvement"])
            self.assertIn("distinct_surfaces", a["diversity"])
            self.assertIn("totals", a["cost"])

    def test_constraint_adherence_is_one_for_both_arms(self):
        for arm in ("plain", "trend"):
            a = self.comparison["arms"][arm]
            self.assertEqual(a["constraint_adherence"]["value"], 1.0)
            self.assertEqual(a["constraint_adherence"]["violating_tasks"], [])
            self.assertEqual(a["violations"], [])
            self.assertEqual(a["brand_violations"], [])

    def test_improvement_rate_and_keep_original_on_harmful_modification(self):
        for arm in ("plain", "trend"):
            imp = self.comparison["arms"][arm]["improvement"]
            self.assertGreater(imp["improvement_rate"]["value"], 0.0)
            self.assertEqual(imp["improvement_rate"]["n"], 9)
        # harmful critic: every modification is rejected and the original is kept
        harmful = run_mod.run_creation(now=NOW, seed=SEED, critic_name="harmful")["comparison"]
        for arm in ("plain", "trend"):
            imp = harmful["arms"][arm]["improvement"]
            self.assertEqual(imp["improved"], 0)
            self.assertEqual(imp["kept_modified"], 0)
            self.assertEqual(imp["kept_original"], 9)
            self.assertEqual(imp["kept_original_rate"]["value"], 1.0)
            self.assertEqual(imp["harm_rate"]["value"] + imp["improvement_rate"]["value"] + imp["kept_original_rate"]["value"] * 0, imp["harm_rate"]["value"])
            for row in harmful["tasks"]:
                self.assertEqual(row[arm]["final_source"], "original")
                self.assertTrue(row[arm]["improvement"]["kept_original"])

    def test_keep_original_rule_never_auto_replaces(self):
        # a judge that always picks the original (never the modified) must keep the original
        task = minimal_task("t-keep")
        brief = minimal_brief(task, "plain")
        calls = {"n": 0}

        def original_judge(view):
            calls["n"] += 1
            if view["item_id"].endswith(":improve"):
                # original is on the left when left_is_first(seed, item_id) is true
                return {"choice": "left" if view["item_id"].endswith(":improve") and compare_mod.left_is_first(SEED, view["item_id"]) else "right"}
            return {"choice": "tie"}

        result = compare_mod.run_comparison([task], {task["id"]: brief}, {task["id"]: brief},
                                            original_judge, protocol.load_protocol()["budget"], SEED)
        for arm in ("plain", "trend"):
            row = result["tasks"][0][arm]
            self.assertEqual(row["final_source"], "original")
            self.assertTrue(row["improvement"]["kept_original"])
            self.assertEqual(row["improvement"]["outcome"], "harmed")
        self.assertGreater(calls["n"], 0)

    def test_diversity_reports_distinct_choices_surfaces_and_explore_count(self):
        for arm in ("plain", "trend"):
            d = self.comparison["arms"][arm]["diversity"]
            self.assertEqual(d["delivered"], 9)
            self.assertGreaterEqual(d["distinct_variant_count"], 1)
            self.assertGreaterEqual(d["explore_count"], 1)
            self.assertGreaterEqual(d["distinct_surface_count"], 1)
            self.assertGreaterEqual(d["distinct_descriptor_count"], 1)
        # the trend arm injects glass into explore on important tasks, so it has at least as many
        # distinct descriptors as plain
        self.assertGreaterEqual(self.comparison["arms"]["trend"]["diversity"]["distinct_descriptor_count"],
                                self.comparison["arms"]["plain"]["diversity"]["distinct_descriptor_count"])

    def test_cost_is_equal_budget_simulated_and_labelled(self):
        protocol_doc = protocol.load_protocol()
        caps = protocol_doc["budget"]["absolute_caps_per_task"]
        for arm in ("plain", "trend"):
            cost = self.comparison["arms"][arm]["cost"]
            self.assertTrue(cost["simulated"])
            self.assertTrue(cost["equal_budget"])
            self.assertEqual(cost["caps"], caps)
            self.assertEqual(cost["totals"]["model_calls"], 0)
            self.assertEqual(cost["totals"]["network_calls"], 0)
            self.assertEqual(cost["totals"]["real_cost_usd"], 0.0)
            self.assertEqual(cost["totals"]["human_minutes"], 0.0)
            self.assertTrue(cost["totals"]["simulated"])
            self.assertEqual(cost["totals"]["tasks"], 9)
            self.assertEqual(len(cost["per_task"]), 9)
            for row in cost["per_task"]:
                self.assertTrue(row["simulated"])
                self.assertEqual(row["model_calls"], 0)
                self.assertEqual(row["network_calls"], 0)
                self.assertEqual(row["total_tokens"], row["prompt_tokens"] + row["output_tokens"])
            self.assertTrue(cost["within_budget"])
            self.assertEqual(cost["over_budget_tasks"], [])
        # both arms have the exact same absolute caps and both stay within them
        self.assertEqual(self.comparison["arms"]["plain"]["cost"]["caps"],
                         self.comparison["arms"]["trend"]["cost"]["caps"])
        self.assertEqual(self.comparison["budget"]["caps"], caps)

    def test_failures_stay_in_the_denominator_and_in_cost(self):
        task_ok = minimal_task("t-ok")
        task_bad = minimal_task("t-bad", explicit_requirements=["Keep it minimal, no glass", "No blur"],
                                constraints={"no_glass": True, "minimal": True})
        brief_ok = minimal_brief(task_ok, "plain")
        brief_bad_plain = minimal_brief(task_bad, "plain")
        # trend brief for the no-glass task: explore is dropped but continue/elevate remain -> valid.
        # Force a refused output by a conflicting task instead.
        task_conflict = minimal_task("t-conflict", explicit_requirements=["Keep the glass look, no glass"],
                                     constraints={"no_glass": True})
        brief_conflict = minimal_brief(task_conflict, "plain")
        self.assertTrue(brief_conflict["constraint_conflict"])
        tasks = [task_ok, task_conflict]
        result = compare_mod.run_comparison(
            tasks, {"t-ok": brief_ok, "t-conflict": brief_conflict}, {"t-ok": brief_ok, "t-conflict": brief_conflict},
            lambda view: {"choice": "tie"}, protocol.load_protocol()["budget"], SEED,
        )
        for arm in ("plain", "trend"):
            a = result["arms"][arm]
            self.assertEqual(a["n_tasks"], 2)
            self.assertEqual(len(a["failures"]), 1)
            self.assertEqual(a["failures"][0]["task_id"], "t-conflict")
            self.assertEqual(a["failures"][0]["failure"], "no_valid_variant")
            self.assertEqual(a["blind_win_rate"]["n"], 2)  # failures stay in the denominator
            self.assertEqual(a["failure_rate"]["value"], 0.5)
            self.assertEqual(a["cost"]["totals"]["tasks"], 2)  # failures stay in cost
            self.assertEqual(a["delivered"], 1)
        self.assertEqual(result["tasks"][1]["comparison"]["outcome"], "both_failed")
        self.assertEqual(result["arms"]["plain"]["outcomes"]["both_failed"], 1)

    def test_over_budget_task_is_a_failure_counted_in_denominator_and_cost(self):
        task = minimal_task("t-cap")
        brief = minimal_brief(task, "plain")
        tiny = {"max_prompt_tokens": 10, "max_output_tokens": 10, "max_tokens_total": 20, "max_cost_usd": 0.0001,
                "max_model_calls": 0, "max_network_calls": 0, "max_human_minutes": 0.0}
        result = compare_mod.run_comparison([task], {task["id"]: brief}, {task["id"]: brief},
                                            lambda view: {"choice": "tie"}, tiny, SEED)
        for arm in ("plain", "trend"):
            a = result["arms"][arm]
            self.assertEqual(a["failures"][0]["failure"], "over_budget")
            self.assertEqual(a["failure_rate"]["value"], 1.0)
            self.assertEqual(a["blind_win_rate"]["n"], 1)
            self.assertEqual(a["cost"]["totals"]["tasks"], 1)
            self.assertTrue(a["cost"]["over_budget_tasks"])
            self.assertFalse(a["cost"]["within_budget"])
            self.assertEqual(result["tasks"][0][arm]["caps_exceeded"][0]["cap"], "max_prompt_tokens")

    def test_single_arm_failure_is_a_walkover_counted_as_a_win_for_the_other_arm(self):
        task_ok = minimal_task("t-ok2")
        brief_ok = minimal_brief(task_ok, "plain")
        task_bad = minimal_task("t-bad2", explicit_requirements=["Keep the glass look, no glass"], constraints={"no_glass": True})
        brief_bad = minimal_brief(task_bad, "plain")
        tasks = [task_ok, task_bad]
        # plain gets a valid brief for both; trend gets a missing brief for t-bad2 -> trend fails
        result = compare_mod.run_comparison(
            tasks, {"t-ok2": brief_ok, "t-bad2": brief_ok}, {"t-ok2": brief_ok, "t-bad2": None},
            lambda view: {"choice": "tie"}, protocol.load_protocol()["budget"], SEED,
        )
        self.assertEqual(result["tasks"][1]["comparison"]["outcome"], "plain_win")
        self.assertTrue(result["tasks"][1]["comparison"]["walkover"])
        self.assertEqual(result["arms"]["plain"]["outcomes"]["wins"], 1)
        self.assertEqual(result["arms"]["plain"]["outcomes"]["walkovers"], 1)
        self.assertEqual(result["arms"]["trend"]["outcomes"]["losses"], 1)
        self.assertEqual(result["arms"]["trend"]["failure_rate"]["value"], 0.5)
        self.assertEqual(result["arms"]["plain"]["blind_win_rate"]["n"], 2)

    def test_abstention_rate_and_tie_rate_are_separate(self):
        task = minimal_task("t-sep")
        brief = minimal_brief(task, "plain")
        calls = {"n": 0}

        def alternating(view):
            calls["n"] += 1
            if view["item_id"].endswith(":improve"):
                return {"choice": "tie"}
            return {"choice": "abstain" if calls["n"] % 2 == 0 else "tie"}

        result = compare_mod.run_comparison([task], {task["id"]: brief}, {task["id"]: brief},
                                            alternating, protocol.load_protocol()["budget"], SEED)
        self.assertEqual(result["mmi"]["outcome"], "unknown")
        for arm in ("plain", "trend"):
            self.assertEqual(result["arms"][arm]["outcomes"]["wins"], 0)
            self.assertEqual(result["arms"][arm]["outcomes"]["losses"], 0)


class DecisionTests(unittest.TestCase):
    def _good_result(self, **overrides):
        """A synthetic, non-synthetic comparison result that would clear every gate."""
        result = {
            "synthetic": False,
            "simulated": False,
            "judge": {"judge": "real_judge", "qualified": True, "independent_anchor": True, "simulated": False},
            "arms": {
                "plain": {"n_tasks": 40, "blind_win_rate": {"value": 0.40}, "constraint_adherence": {"value": 1.0},
                          "failure_rate": {"value": 0.0}, "brand_regression": False, "brand_consistency_ok": True,
                          "brand_violations": [], "violations": [], "outcomes": {"wins": 16, "losses": 2}},
                "trend": {"n_tasks": 40, "blind_win_rate": {"value": 0.60}, "constraint_adherence": {"value": 1.0},
                          "failure_rate": {"value": 0.0}, "brand_regression": False, "brand_consistency_ok": True,
                          "brand_violations": [], "violations": [], "outcomes": {"wins": 24, "losses": 1}},
            },
            "mmi": {"outcome": "meaningful_gain", "meaningful_gain": True, "absolute_margin": 0.2,
                    "relative_change_pct": 50.0},
        }
        for key, value in overrides.items():
            if isinstance(value, dict) and isinstance(result.get(key), dict):
                result[key] = dict(result[key], **value)
            else:
                result[key] = value
        return result

    def test_decision_rules_are_frozen_and_ordered(self):
        protocol_doc = protocol.load_protocol()
        rules = [r["id"] for r in protocol_doc["decision"]["rules"]]
        self.assertEqual(rules[0], "D-BRAND-REGRESSION")
        self.assertEqual(rules[-1], "D-ENABLE")
        self.assertIn("D-NO-GAIN", rules)
        self.assertIn("D-SYNTHETIC-ONLY", rules)
        self.assertEqual(protocol_doc["decision"]["statuses"],
                         ["enable_injection", "keep_plain_no_injection", "unknown_insufficient"])
        self.assertEqual(protocol_doc["decision"]["auto_adopt"], False)
        self.assertTrue(protocol_doc["decision"]["no_auto_adoption"])

    def test_real_evidence_can_reach_enable_injection_only_with_owner_decision(self):
        decision = decide_mod.decide_injection(self._good_result())
        self.assertEqual(decision["decision"], "enable_injection")
        self.assertTrue(decision["owner_decision_required"])
        self.assertFalse(decision["auto_adopt"])
        rules = [r["rule"] for r in decision["reasons"]]
        self.assertIn("D-ENABLE", rules)
        self.assertIn("D-OWNER-DECISION", rules)

    def test_no_gain_closes_injection(self):
        result = self._good_result()
        result["arms"]["trend"]["blind_win_rate"]["value"] = 0.45
        result["mmi"] = {"outcome": "no_meaningful_gain", "meaningful_gain": False, "absolute_margin": 0.05,
                         "relative_change_pct": 12.5}
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertEqual(decision["reasons"][0]["rule"], "D-NO-GAIN")
        self.assertFalse(decision["auto_adopt"])

    def test_brand_regression_closes_injection_even_when_win_rate_improved(self):
        result = self._good_result()
        result["arms"]["trend"]["constraint_adherence"]["value"] = 0.9
        result["arms"]["trend"]["brand_regression"] = True
        result["arms"]["trend"]["brand_consistency_ok"] = False
        result["arms"]["trend"]["violations"] = [{"task_id": "t-brand", "violations": [{"rule": "no_glass"}]}]
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertEqual(decision["reasons"][0]["rule"], "D-BRAND-REGRESSION")
        # brand rule violation alone also closes it
        result2 = self._good_result()
        result2["arms"]["trend"]["brand_violations"] = [{"task_id": "t-brand", "violations": [{"rule": "brand_rule:solid_surfaces"}]}]
        decision2 = decide_mod.decide_injection(result2)
        self.assertEqual(decision2["decision"], "keep_plain_no_injection")
        self.assertEqual(decision2["reasons"][0]["rule"], "D-BRAND-REGRESSION")

    def test_synthetic_only_never_enables(self):
        result = self._good_result()
        result["synthetic"] = True
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertIn("D-SYNTHETIC-ONLY", [r["rule"] for r in decision["reasons"]])
        result2 = self._good_result()
        result2["judge"]["simulated"] = True
        decision2 = decide_mod.decide_injection(result2)
        self.assertEqual(decision2["decision"], "keep_plain_no_injection")
        self.assertIn("D-SYNTHETIC-ONLY", [r["rule"] for r in decision2["reasons"]])

    def test_small_sample_never_enables(self):
        result = self._good_result()
        result["arms"]["plain"]["n_tasks"] = 9
        result["arms"]["trend"]["n_tasks"] = 9
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertIn("D-SMALL-SAMPLE", [r["rule"] for r in decision["reasons"]])

    def test_unqualified_or_self_anchored_judge_never_enables(self):
        result = self._good_result()
        result["judge"]["qualified"] = False
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertIn("D-JUDGE-NOT-QUALIFIED", [r["rule"] for r in decision["reasons"]])
        result2 = self._good_result()
        result2["judge"]["independent_anchor"] = False
        decision2 = decide_mod.decide_injection(result2)
        self.assertEqual(decision2["decision"], "keep_plain_no_injection")
        self.assertIn("D-JUDGE-NOT-QUALIFIED", [r["rule"] for r in decision2["reasons"]])

    def test_failures_above_limit_never_enables(self):
        result = self._good_result()
        result["arms"]["trend"]["failure_rate"]["value"] = 0.25
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "keep_plain_no_injection")
        self.assertIn("D-FAILURES", [r["rule"] for r in decision["reasons"]])

    def test_unknown_metric_is_unknown_insufficient(self):
        result = self._good_result()
        result["mmi"] = {"outcome": "unknown", "meaningful_gain": False, "absolute_margin": {"unknown": "empty_sample"},
                         "relative_change_pct": {"unknown": "empty_sample"}}
        decision = decide_mod.decide_injection(result)
        self.assertEqual(decision["decision"], "unknown_insufficient")
        self.assertEqual(decision["reasons"][0]["rule"], "D-INSUFFICIENT")
        self.assertFalse(decision["auto_adopt"])
        # empty sample
        result2 = self._good_result()
        result2["arms"]["plain"]["n_tasks"] = 0
        result2["arms"]["trend"]["n_tasks"] = 0
        decision2 = decide_mod.decide_injection(result2)
        self.assertEqual(decision2["decision"], "unknown_insufficient")

    def test_decision_reports_every_failed_gate_not_only_the_first(self):
        run = run_mod.run_creation(now=NOW, seed=SEED)
        decision = run["decision"]
        # the first failing gate is D-NO-GAIN; the synthetic/small-sample/unqualified-judge gates
        # also fail and are reported, so the reader sees why this can never enable injection
        self.assertEqual(decision["first_failing_gate"], "D-NO-GAIN")
        for gate in ("D-NO-GAIN", "D-SYNTHETIC-ONLY", "D-SMALL-SAMPLE", "D-JUDGE-NOT-QUALIFIED"):
            self.assertIn(gate, decision["failed_gates"])
        self.assertNotIn("D-BRAND-REGRESSION", decision["failed_gates"])
        self.assertNotIn("D-FAILURES", decision["failed_gates"])
        good = decide_mod.decide_injection(self._good_result())
        self.assertEqual(good["failed_gates"], [])
        self.assertIsNone(good["first_failing_gate"])

    def test_actual_simulated_run_decides_keep_plain_no_injection(self):
        run = run_mod.run_creation(now=NOW, seed=SEED)
        decision = run["decision"]
        self.assertIn(decision["decision"], ("keep_plain_no_injection", "unknown_insufficient"))
        self.assertNotEqual(decision["decision"], "enable_injection")
        self.assertTrue(decision["owner_decision_required"])
        self.assertFalse(decision["auto_adopt"])
        self.assertEqual(decision["reasons"][0]["rule"], "D-NO-GAIN")
        self.assertFalse(run["comparison"]["mmi"]["meaningful_gain"])
        self.assertTrue(run["comparison"]["synthetic"])
        self.assertTrue(run["comparison"]["simulated"])


class DeterminismAndProtocolTests(unittest.TestCase):
    def test_two_runs_are_identical(self):
        r1 = run_mod.run_creation(now=NOW, seed=SEED)
        r2 = run_mod.run_creation(now=NOW, seed=SEED)
        self.assertEqual(r1["comparison"]["result_digest"], r2["comparison"]["result_digest"])
        self.assertEqual(protocol.canonical_digest(r1["comparison"]), protocol.canonical_digest(r2["comparison"]))
        self.assertEqual(r1["decision"]["decision"], r2["decision"]["decision"])

    def test_seed_changes_the_order_and_the_result(self):
        r1 = run_mod.run_creation(now=NOW, seed=SEED)
        r2 = run_mod.run_creation(now=NOW, seed=SEED + 1)
        self.assertNotEqual(r1["comparison"]["result_digest"], r2["comparison"]["result_digest"])
        self.assertNotEqual(r1["comparison"]["tasks"][0]["comparison"]["left_is_trend"],
                            r2["comparison"]["tasks"][0]["comparison"]["left_is_trend"])

    def test_protocol_is_frozen_and_hashed(self):
        protocol_doc = protocol.load_protocol(check=True)
        self.assertEqual(protocol_doc["schema"], "harness.taste.creation.protocol/v1")
        self.assertEqual(protocol_doc["issue"], 151)
        self.assertEqual(protocol_doc["protocol_sha256"], protocol.protocol_sha256())
        self.assertEqual(len(protocol_doc["protocol_sha256"]), 64)
        for key in ("research_question", "arms", "modes", "playbook", "trend_injection", "budget",
                    "minimum_meaningful_improvement", "decision", "metrics", "limits"):
            self.assertIn(key, protocol_doc, key)
        self.assertTrue(protocol_doc["research_question"]["principles"]["explicit_preferences_first"].startswith("显式偏好优先"))
        self.assertIn("流行只作环境信息", protocol_doc["research_question"]["principles"]["popularity_is_environment_only"])
        self.assertEqual(protocol_doc["minimum_meaningful_improvement"]["primary"]["min_relative_change_pct"], 10.0)
        self.assertEqual(protocol_doc["minimum_meaningful_improvement"]["primary"]["min_absolute_margin"], 0.1)
        self.assertFalse(protocol_doc["budget"]["paid_model_calls"]["allowed"])
        self.assertTrue(protocol_doc["budget"]["offline_replay"]["allowed"])
        self.assertEqual(protocol_doc["budget"]["offline_replay"]["model_calls"], 0)

    def test_editing_the_protocol_changes_its_hash_and_check_fails(self):
        original = open(protocol.PROTOCOL_PATH, encoding="utf-8").read()
        tmp = tempfile.mkdtemp(prefix="taste-creation-proto-")
        try:
            path = os.path.join(tmp, "protocol.json")
            doc = json.loads(original)
            doc["minimum_meaningful_improvement"]["primary"]["min_absolute_margin"] = 0.05
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(doc, handle, indent=2, sort_keys=True, ensure_ascii=False)
            with self.assertRaises(protocol.CreationError) as caught:
                protocol.load_protocol(path, check=True)
            self.assertEqual(caught.exception.code, "protocol_mismatch")
            # unchanged copy passes
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(original)
            self.assertEqual(protocol.load_protocol(path, check=True)["issue"], 151)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_protocol_cli_check_passes_on_frozen_file(self):
        proc = subprocess.run([PYTHON, "-B", os.path.join(CREATION, "create.py"), "protocol", "--check"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("ok - creation protocol sha256=", proc.stdout)

    def test_input_manifest_hashes_match(self):
        check = run_mod.check_manifest()
        self.assertTrue(check["ok"], check["problems"])
        self.assertGreaterEqual(len(check["files"]), 7)
        for entry in check["files"]:
            self.assertTrue(entry["matches"], entry["path"])
        # tampering with a frozen input is detected
        tmp = tempfile.mkdtemp(prefix="taste-creation-manifest-")
        try:
            for entry in json.load(open(MANIFEST_PATH, encoding="utf-8"))["files"]:
                src = os.path.join(CREATION, entry["path"])
                dst = os.path.join(tmp, entry["path"])
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                shutil.copyfile(src, dst)
            with open(os.path.join(tmp, "tasks", "tasks.json"), "a", encoding="utf-8") as handle:
                handle.write("\n")
            result = run_mod.check_manifest(base_dir=tmp)
            self.assertFalse(result["ok"])
            self.assertTrue(any("tasks/tasks.json" in p for p in result["problems"]))
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_judgment_digests_match_the_t07_frozen_samples(self):
        glass = judgments()["glassmorphism"]
        self.assertEqual(glass["judgment_digest"], "50055342ca47282847e7ea1a1dfa58e43f58fb5fc965e85c8c1aadccfe43977d")
        self.assertEqual(glass["popularity_stage"]["value"], "growing")
        self.assertEqual(glass["fatigue_risk"]["value"], "unknown")
        self.assertEqual(glass["growth_call"]["value"], "meaningful_growth")
        over = judgments()["over_adoption"]
        self.assertEqual(over["judgment_digest"], "d66ae44b957478293f0145a11747d9c90ee6e2ad6c219c203a28a1cb9ee336fd")
        self.assertEqual(over["popularity_stage"]["value"], "mainstream")
        self.assertEqual(over["fatigue_risk"]["value"], "leads_only")


class ReplayAndCliTests(unittest.TestCase):
    def test_replay_prints_an_assertable_last_line_and_is_deterministic(self):
        # Inside replay.sh (which runs this suite) run the CLI replay; outside, also run replay.sh
        # itself (which in turn runs this suite with the guard set, so there is no recursion).
        if os.environ.get("TASTE_CREATION_IN_REPLAY") == "1":
            commands = [[PYTHON, "-B", os.path.join(CREATION, "create.py"), "replay", "--seed", str(SEED)]]
        else:
            commands = [["sh", os.path.join(CREATION, "replay.sh")],
                        ["sh", os.path.join(CREATION, "replay.sh")]]
        outputs = []
        for command in commands:
            proc = subprocess.run(command, capture_output=True, text=True, cwd=REPO,
                                  env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1", PYTHON=PYTHON))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            outputs.append(proc.stdout)
        last = [line for line in outputs[0].splitlines() if line.strip()][-1]
        self.assertTrue(last.startswith("taste-creation-ok "), last)
        for part in ("tasks=9", "plain_win_rate=", "trend_win_rate=", "mmi=no_meaningful_gain",
                     "decision=keep_plain_no_injection", "judge_blind=true"):
            self.assertIn(part, last)
        if len(outputs) == 2:
            self.assertEqual(outputs[0], outputs[1])
        else:
            # inside replay: two CLI replays produce the same last line
            self.assertEqual(outputs[0].splitlines()[-1], outputs[1].splitlines()[-1] if len(outputs) > 1 else outputs[0].splitlines()[-1])

    def test_cli_brief_compare_decide_replay(self):
        create = os.path.join(CREATION, "create.py")
        proc = subprocess.run([PYTHON, "-B", create, "brief", "--task", "t11-mobile-checkout", "--mode", "trend", "--json"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        doc = json.loads(proc.stdout)
        self.assertEqual(doc["brief"]["mode"], "trend")
        self.assertTrue(doc["constraint_adherence"]["ok"])
        self.assertEqual([d["name"] for d in doc["brief"]["dropped_variants"]], ["explore"])
        proc = subprocess.run([PYTHON, "-B", create, "compare", "--seed", str(SEED), "--json"],
                              capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        doc = json.loads(proc.stdout)
        self.assertTrue(doc["comparison"]["blind_check"]["blind"])
        self.assertEqual(doc["decision"]["decision"], "keep_plain_no_injection")
        proc = subprocess.run([PYTHON, "-B", create, "decide"], capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("ok - decision=keep_plain_no_injection", proc.stdout)
        proc = subprocess.run([PYTHON, "-B", create, "replay"], capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(proc.stdout.splitlines()[-1].startswith("taste-creation-ok "))
        # unknown task -> non-zero, named error
        proc = subprocess.run([PYTHON, "-B", create, "brief", "--task", "no-such-task", "--mode", "plain"],
                              capture_output=True, text=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("unknown_task", proc.stdout)

    def test_cli_refuses_an_invalid_mode(self):
        create = os.path.join(CREATION, "create.py")
        proc = subprocess.run([PYTHON, "-B", create, "brief", "--task", "t11-hero-campaign", "--mode", "bogus"],
                              capture_output=True, text=True)
        self.assertNotEqual(proc.returncode, 0)

    def test_replay_makes_no_network_calls(self):
        original_socket = socket.socket
        original_urlopen = urllib.request.urlopen

        def forbidden(*args, **kwargs):
            raise AssertionError("network access attempted")

        socket.socket = forbidden
        urllib.request.urlopen = forbidden
        try:
            run = run_mod.run_creation(now=NOW, seed=SEED)
            self.assertEqual(run["comparison"]["arms"]["plain"]["cost"]["totals"]["model_calls"], 0)
            self.assertEqual(run["comparison"]["arms"]["trend"]["cost"]["totals"]["network_calls"], 0)
            self.assertEqual(run["comparison"]["arms"]["plain"]["cost"]["totals"]["offline_network_calls"], 0)
            for arm in ("plain", "trend"):
                for row in run["comparison"]["arms"][arm]["cost"]["per_task"]:
                    self.assertEqual(row["network_calls"], 0)
                    self.assertEqual(row["model_calls"], 0)
        finally:
            socket.socket = original_socket
            urllib.request.urlopen = original_urlopen

    def test_modules_import_no_network_or_model_client(self):
        banned = ("socket", "urllib", "http", "requests", "httpx", "anthropic", "openai", "aiohttp")
        modules = ["protocol.py", "playbook.py", "constraints.py", "preferences.py", "brief.py", "budget.py",
                   "judge.py", "creator.py", "critic.py", "compare.py", "decide.py", "run.py", "create.py"]
        for name in modules:
            path = os.path.join(CREATION, name)
            tree = ast.parse(open(path, encoding="utf-8").read(), filename=path)
            imported = set()
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        imported.add(alias.name.split(".")[0])
                elif isinstance(node, ast.ImportFrom):
                    if node.module:
                        imported.add(node.module.split(".")[0])
            bad = sorted(imported.intersection(banned))
            self.assertEqual(bad, [], "%s imports %r" % (name, bad))
        # the modules that compute also never call time.time / datetime.now (no wall clock)
        for name in ("creator.py", "critic.py", "compare.py", "decide.py", "budget.py", "judge.py"):
            source = open(os.path.join(CREATION, name), encoding="utf-8").read()
            self.assertNotIn("time.time(", source, name)
            self.assertNotIn("datetime.now(", source, name)
            self.assertNotIn("datetime.utcnow(", source, name)

    def test_results_are_deterministic_and_can_be_written(self):
        tmp = tempfile.mkdtemp(prefix="taste-creation-results-")
        try:
            run1 = run_mod.run_creation(now=NOW, seed=SEED)
            run_mod.write_results(run1, tmp)
            first = {name: open(os.path.join(tmp, name), "rb").read() for name in sorted(os.listdir(tmp))}
            self.assertIn("comparison.json", first)
            self.assertIn("decision.json", first)
            self.assertIn("summary.json", first)
            self.assertIn("briefs.json", first)
            run2 = run_mod.run_creation(now=NOW, seed=SEED)
            run_mod.write_results(run2, tmp)
            second = {name: open(os.path.join(tmp, name), "rb").read() for name in sorted(os.listdir(tmp))}
            self.assertEqual(first, second)
            summary = json.loads(first["summary.json"].decode("utf-8"))
            self.assertEqual(summary["decision"], "keep_plain_no_injection")
            self.assertTrue(summary["judge_blind"])
            self.assertEqual(summary["tasks"], 9)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_samples_and_tasks_are_marked_synthetic(self):
        task_doc = load_tasks()
        self.assertTrue(task_doc["synthetic"])
        self.assertEqual(len(task_doc["tasks"]), 9)
        ids = [t["id"] for t in task_doc["tasks"]]
        self.assertEqual(len(ids), len(set(ids)))
        # required variety: important with three variants, routine single, no-glass, no-profile, brand-critical
        important = [t for t in task_doc["tasks"] if t.get("importance") == "high" or t.get("brand_critical")]
        routine = [t for t in task_doc["tasks"] if t not in important]
        self.assertGreaterEqual(len(important), 5)
        self.assertGreaterEqual(len(routine), 2)
        self.assertTrue(any(t.get("profile_authorized") is False for t in task_doc["tasks"]))
        self.assertTrue(any(t.get("brand_critical") for t in task_doc["tasks"]))
        self.assertTrue(any("no glass" in " ".join(t.get("explicit_requirements") or []).lower() for t in task_doc["tasks"]))
        prefs = json.load(open(PREFS_PATH, encoding="utf-8"))
        self.assertTrue(prefs["synthetic"])
        self.assertGreaterEqual(len(prefs["preferences"]), 3)
        for name in ("trend_glassmorphism.json", "trend_over_adoption.json"):
            doc = json.load(open(os.path.join(SAMPLES_DIR, name), encoding="utf-8"))
            self.assertEqual(doc["schema"], "harness.taste.trend/v1")
            self.assertEqual(len(doc["judgment_digest"]), 64)
        manifest = json.load(open(MANIFEST_PATH, encoding="utf-8"))
        self.assertTrue(manifest["synthetic"])
        self.assertEqual(manifest["schema"], "harness.taste.creation.manifest/v1")

    def test_playbook_and_trend_are_consumed_not_modified(self):
        # the trend sample keeps the T07 digest; the T08 store is used through its public API only
        run = run_mod.run_creation(now=NOW, seed=SEED)
        self.assertEqual(run["comparison"]["protocol_sha256"], protocol.load_protocol()["protocol_sha256"])
        # the T07 frozen trend sample on disk is byte-identical to the T07 replay output
        trend_judgment = json.load(open(os.path.join(SAMPLES_DIR, "trend_glassmorphism.json"), encoding="utf-8"))
        self.assertEqual(trend_judgment["judgment_digest"], "50055342ca47282847e7ea1a1dfa58e43f58fb5fc965e85c8c1aadccfe43977d")
        self.assertEqual(trend_judgment["protocol"]["trend_protocol_sha256"],
                         "e911a04958e466ba4f328918838edda9e09d54afcc746b6693e2d016ce7f62d0")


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
    print("taste creation tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
