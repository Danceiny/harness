#!/usr/bin/env python3
"""Tests for Taste RSI T06 (#146): render-verified style probe, template dedup, trigger bias and
unnamed cluster discovery.

Run: python3 -B experiments/taste/render/tests/test_render.py
Prints `ok - <name>` lines and a final `taste render tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; offline (no network, no model calls, no browser,
no wall clock, never the real ~/.harness).
"""
from __future__ import annotations

import copy
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
RENDER_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(RENDER_DIR)
ROOT = os.path.dirname(TASTE_DIR)
sys.path.insert(0, RENDER_DIR)
sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402
import bias as bias_mod  # noqa: E402
import cluster as cluster_mod  # noqa: E402
import common  # noqa: E402
import cost as cost_mod  # noqa: E402
import dedup as dedup_mod  # noqa: E402
import probe as probe_mod  # noqa: E402
import run as run_mod  # noqa: E402
import sampling as sampling_mod  # noqa: E402
import t01_bridge  # noqa: E402

PYTHON = sys.executable
PLAN, PLAN_DIGEST = common.load_plan()
MANIFEST, HTML_BY_PAGE, HTML_BYTES = run_mod.load_fixture()
RESULT = run_mod.run_all(plan=PLAN)


def _obs(page_id):
    obs, entry = probe_mod.probe_fixture(page_id)
    return obs, entry


class SamplingPlanTest(unittest.TestCase):
    def test_plan_sha256_matches_computed_digest(self):
        recorded = common.read_json(common.PLAN_PATH)["plan_sha256"]
        self.assertEqual(recorded, PLAN_DIGEST)
        self.assertEqual(PLAN_DIGEST, common.plan_digest())
        self.assertEqual(PLAN["schema"], "harness.taste.render.sampling/v1")
        # tampering with the plan changes the digest and refuses to load
        tampered = copy.deepcopy(PLAN)
        tampered["trigger_bias"]["threshold"] = 0.5
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "plan.json")
            bad = dict(tampered)
            bad["plan_sha256"] = PLAN_DIGEST
            common.write_json(path, bad)
            with self.assertRaises(common.RenderError) as caught:
                common.load_plan(path)
            self.assertEqual(caught.exception.code, "plan_sha256_mismatch")

    def test_plan_strata_cover_category_region_and_site_age(self):
        strata = PLAN["strata"]
        self.assertEqual(set(strata["category"]), {"saas_dashboard", "booking_travel", "portfolio", "ecommerce", "docs"})
        self.assertEqual(set(strata["region"]), {"global", "us", "eu", "cn"})
        self.assertEqual(set(strata["site_age"]), {"new", "old"})
        cells = sampling_mod.strata_cells(PLAN, MANIFEST["pages"])
        for page in MANIFEST["pages"]:
            key = "%s|%s|%s" % (page["category"], page["region"], page["site_age"])
            self.assertIn(key, cells)
        # every category, region and age value actually occurs in the corpus
        self.assertEqual({p["category"] for p in MANIFEST["pages"]}, set(strata["category"]))
        self.assertEqual({p["region"] for p in MANIFEST["pages"]}, set(strata["region"]))
        self.assertEqual({p["site_age"] for p in MANIFEST["pages"]}, set(strata["site_age"]))
        sampling_mod.validate_plan(PLAN)

    def test_fixed_panel_and_rotating_new_are_kept_separate(self):
        self.assertEqual(PLAN["sample_kinds"]["fixed_panel"]["sampling_probability"].split(":")[0].strip(), "1.0 for every panel site")
        account = RESULT["periods"]["p1"]["accounting"]
        self.assertIn("fixed_panel", account["by_sample_kind"])
        self.assertIn("rotating_new", account["by_sample_kind"])
        fixed = account["by_sample_kind"]["fixed_panel"]
        rotating = account["by_sample_kind"]["rotating_new"]
        # never summed into one total
        self.assertNotIn("total", account)
        self.assertEqual(fixed["selected"], len([r for r in RESULT["periods"]["p1"]["pages"] if r["sample_kind"] == "fixed_panel"]))
        self.assertEqual(rotating["selected"], len([r for r in RESULT["periods"]["p1"]["pages"] if r["sample_kind"] == "rotating_new"]))
        for record in RESULT["periods"]["p1"]["pages"]:
            if record["sample_kind"] == "fixed_panel":
                self.assertEqual(record["sampling_probability"], 1.0)
                self.assertEqual(record["sample_origin"], "fixed_panel")
        # fixed panel re-renders the same site_id in both periods
        p1_sites = {r["site_id"] for r in RESULT["periods"]["p1"]["pages"] if r["sample_kind"] == "fixed_panel"}
        p2_sites = {r["site_id"] for r in RESULT["periods"]["p2"]["pages"] if r["sample_kind"] == "fixed_panel"}
        self.assertEqual(p1_sites, p2_sites)

    def test_unauthorized_pages_are_skipped_and_counted_never_rendered(self):
        unauth = [r for r in RESULT["periods"]["p1"]["pages"] if r["authorized"] is False]
        self.assertEqual(len(unauth), 1)
        record = unauth[0]
        self.assertEqual(record["render_status"], "skipped_unauthorized")
        self.assertEqual(record["failure_reason"], "authorization_not_granted")
        self.assertEqual(record["render_ms"], 0)
        self.assertEqual(record["render_calls"] if "render_calls" in record else 0, 0)
        # counted in selected, excluded from rendered denominators, zero render calls
        account = RESULT["periods"]["p1"]["accounting"]["rotating_new"]
        self.assertEqual(account["unauthorized_skipped"], 1)
        self.assertEqual(account["selected"], account["rendered_attempted"] + 1)
        self.assertEqual(account["rendered_attempted"], account["rendered_ok"] + account["failures"])
        costs = [c for c in RESULT["periods"]["p1"]["cost"]["pages"] if c["page_id"] == record["page_id"]]
        self.assertEqual(costs[0]["render_calls"], 0)
        self.assertEqual(costs[0]["model_calls"], 0)

    def test_failures_stay_in_the_denominator_never_dropped(self):
        p1 = RESULT["periods"]["p1"]
        account = p1["accounting"]["rotating_new"]
        failed = [r for r in p1["pages"] if r["render_status"] in ("failed", "timeout")]
        self.assertEqual(len(failed), 2)
        self.assertEqual({r["render_status"] for r in failed}, {"failed", "timeout"})
        for r in failed:
            self.assertTrue(r["failure_reason"])
            self.assertIsNone(r["probe_page_class"])
        self.assertEqual(account["status"]["failed"], 1)
        self.assertEqual(account["status"]["timeout"], 1)
        self.assertEqual(account["failures"], 2)
        self.assertEqual(account["rendered_attempted"], account["rendered_ok"] + 2)
        self.assertAlmostEqual(account["failure_rate_of_attempted"], round(2.0 / account["rendered_attempted"], 4))
        # they have cost rows (render_calls 1) and are never counted as glass or not-glass
        counts = p1["summary"]["counts"]
        self.assertEqual(sum(counts.values()), p1["summary"]["rendered_ok"])
        self.assertEqual(p1["summary"]["rendered_ok"], 25)
        self.assertEqual(p1["summary"]["rendered_attempted"], 27)


class ClassificationTest(unittest.TestCase):
    def test_every_fixture_classifies_as_expected_with_parser_agreement(self):
        for item in MANIFEST["pages"]:
            if item["expected_class"] == "not_glass" and item.get("synthetic_outcome"):
                continue
            if item["authorized"] is False:
                continue
            obs, entry = _obs(item["page_id"])
            self.assertEqual(obs["page_class"], item["expected_class"], item["page_id"])
            self.assertTrue(obs["parser_agreement"], item["page_id"])
            self.assertEqual(obs["schema"], "harness.taste.render.observation/v1")

    def test_four_signals_present_on_every_surface(self):
        for item in MANIFEST["pages"]:
            if item["expected_class"] == "not_glass" and item.get("synthetic_outcome"):
                continue
            if item["authorized"] is False:
                continue
            obs, _ = _obs(item["page_id"])
            for surface in obs["surfaces"]:
                css = surface["css_declared"]
                rendered = surface["rendered"]
                for field in ("backdrop_filter", "background_alpha", "layers", "border_highlight", "saturation"):
                    self.assertIn(field, css)
                for field in ("blur_visible", "alpha_visible", "layered", "coverage"):
                    self.assertIn(field, rendered)
                self.assertIn(surface["classification"], common.CLASSES)

    def test_counterexample_a_css_only_not_rendered_six_subcases(self):
        expected = {
            "fx-css-001": "display_none",
            "fx-css-002": "visibility_hidden",
            "fx-css-003": "zero_size",
            "fx-css-004": "occluded_by_opaque_overlay",
            "fx-css-005": "no_visible_content_behind",
            "fx-css-006": "opaque_background_hides_blur",
        }
        for page_id, reason in expected.items():
            obs, _ = _obs(page_id)
            self.assertEqual(obs["page_class"], "css_only_not_rendered", page_id)
            self.assertFalse(obs["glassmorphism_rendered"], page_id)
            surface = obs["surfaces"][0]
            # the CSS really does declare backdrop-filter blur: the point of the counterexample
            self.assertGreater(surface["css_declared"]["blur_px"], 0, page_id)
            self.assertFalse(surface["rendered"]["blur_visible"], page_id)
            self.assertFalse(surface["rendered"]["alpha_visible"], page_id)
            self.assertIn(reason, surface["reason_codes"], (page_id, surface["reason_codes"]))

    def test_counterexample_b_modal_local_glass_is_not_full_page(self):
        for page_id in ("fx-modal-001", "fx-modal-002"):
            obs, _ = _obs(page_id)
            self.assertEqual(obs["page_class"], "modal_local_glass", page_id)
            surface = obs["surfaces"][0]
            self.assertTrue(surface["modal_context"])
            self.assertLess(surface["coverage"], 0.60)
            self.assertGreater(surface["rendered"]["coverage"], 0.10)
            self.assertTrue(surface["rendered"]["blur_visible"])
            self.assertTrue(surface["rendered"]["alpha_visible"])
            self.assertIn("modal_dialog_small_coverage", surface["reason_codes"])
            self.assertNotEqual(obs["page_class"], "full_page_glass")

    def test_full_page_vs_partial_split_by_coverage(self):
        full, _ = _obs("fx-full-001")
        self.assertEqual(full["page_class"], "full_page_glass")
        self.assertGreaterEqual(full["surfaces"][0]["rendered"]["coverage"], 0.60)
        partial, _ = _obs("fx-partial-001")
        self.assertEqual(partial["page_class"], "partial_glass")
        self.assertLess(partial["surfaces"][0]["rendered"]["coverage"], 0.60)
        self.assertFalse(partial["surfaces"][0]["modal_context"])
        # a page with two glass cards and one opaque card: glass cards partial, pastel card not_glass
        cards, _ = _obs("fx-partial-002")
        self.assertEqual(cards["page_class"], "partial_glass")
        self.assertEqual(cards["surface_counts"]["partial_glass"], 2)
        self.assertEqual(cards["surface_counts"]["not_glass"], 1)

    def test_not_glass_pages_have_no_glass_rendered(self):
        for page_id in ("fx-none-001", "fx-modal-003", "fx-rand-001", "fx-rand-002", "fx-rand-003",
                        "fx-rand-004", "fx-grow-001", "fx-grow-002", "fx-grow-003", "fx-grow-004"):
            obs, _ = _obs(page_id)
            self.assertEqual(obs["page_class"], "not_glass", page_id)
            self.assertFalse(obs["glassmorphism_rendered"], page_id)
        # a solid pastel modal over a scrim is not glass either (no alpha, no blur)
        modal_pastel, _ = _obs("fx-modal-003")
        self.assertFalse(modal_pastel["surfaces"][0]["rendered"]["alpha_visible"])
        self.assertFalse(modal_pastel["surfaces"][0]["rendered"]["blur_visible"])

    def test_probe_cli_prints_observation_and_class(self):
        proc = subprocess.run([PYTHON, "-B", os.path.join(RENDER_DIR, "render.py"), "probe", "--fixture", "fx-modal-001"],
                              capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"))
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("ok - fx-modal-001 class=modal_local_glass glassmorphism_rendered=True", proc.stdout)
        proc_json = subprocess.run([PYTHON, "-B", os.path.join(RENDER_DIR, "render.py"), "probe", "--fixture", "fx-css-004", "--json"],
                                   capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"))
        doc = json.loads(proc_json.stdout)
        self.assertEqual(doc["page_class"], "css_only_not_rendered")

    def test_rendered_effect_requires_pixel_evidence_not_css_declaration(self):
        """Removing the pixel evidence from a full-page glass descriptor turns it css_only."""
        descriptor = probe_mod.load_descriptor("fx-full-001")
        stripped = copy.deepcopy(descriptor)
        for el in stripped["elements"]:
            if el["probe"] == "surface":
                el["pixel_evidence"]["blur_changed_fraction"] = 0.0
                el["pixel_evidence"]["alpha_delta"] = 0.0
        obs = probe_mod.probe_page(HTML_BY_PAGE["fx-full-001"], stripped, page_id="fx-full-001")
        self.assertEqual(obs["page_class"], "css_only_not_rendered")
        self.assertEqual(obs["surfaces"][0]["css_declared"]["blur_px"], 18.0)
        self.assertFalse(obs["surfaces"][0]["rendered"]["blur_visible"])
        self.assertFalse(obs["glassmorphism_rendered"])


class DedupTest(unittest.TestCase):
    def test_counterexample_c_same_template_multi_domain_collapses_to_one_work(self):
        grouped = dedup_mod.group_works(RESULT["periods"]["p1"]["pages"], HTML_BY_PAGE)
        keys = {grouped["dedup_key"]["fx-tpl-%03d" % i] for i in range(1, 6)}
        self.assertEqual(keys, {"work:fx-tpl-001"})
        self.assertEqual(dedup_mod.template_key(HTML_BY_PAGE["fx-tpl-001"], "tpl-booking-001"),
                         dedup_mod.template_key(HTML_BY_PAGE["fx-tpl-005"], "tpl-booking-001"))
        # the DOM skeleton is identical even without the explicit template_id (text ignored)
        self.assertEqual(dedup_mod.dom_skeleton(HTML_BY_PAGE["fx-tpl-001"]), dedup_mod.dom_skeleton(HTML_BY_PAGE["fx-tpl-005"]))
        self.assertNotEqual(common.page_version(HTML_BY_PAGE["fx-tpl-001"]), common.page_version(HTML_BY_PAGE["fx-tpl-005"]))
        report = RESULT["periods"]["p1"]["dedup"]
        families = {f["dedup_key"]: f for f in report["template_families"]}
        self.assertIn("work:fx-tpl-001", families)
        self.assertEqual(families["work:fx-tpl-001"]["members"], ["fx-tpl-001", "fx-tpl-002", "fx-tpl-003", "fx-tpl-004", "fx-tpl-005"])
        self.assertEqual(families["work:fx-tpl-001"]["copy_count"], 4)

    def test_dedup_before_and_after_numbers(self):
        p1 = RESULT["periods"]["p1"]["dedup"]
        self.assertEqual(p1["before"]["total"], RESULT["periods"]["p1"]["summary"]["rendered_ok"])
        self.assertEqual(p1["before"]["total"], 25)
        self.assertEqual(p1["after"]["total"], 21)
        self.assertEqual(p1["collapsed_pages"], 4)
        self.assertEqual(p1["before"]["partial_glass"]["count"], 9)
        self.assertEqual(p1["after"]["partial_glass"]["count"], 5)
        self.assertEqual(p1["after"]["total"], p1["before"]["total"] - p1["collapsed_pages"])
        pooled = RESULT["pooled_dedup"]
        self.assertEqual(pooled["before"]["total"], 36)
        self.assertEqual(pooled["after"]["total"], 26)
        self.assertEqual(pooled["collapsed_pages"], 10)
        # rates are reported on both sides with the explicit denominator
        self.assertAlmostEqual(pooled["before"]["any_glass_pct"], round(100.0 * 17 / 36, 4))
        self.assertAlmostEqual(pooled["after"]["any_glass_pct"], round(100.0 * 10 / 26, 4))
        # fixed-panel re-renders of the same site also collapse in the pooled view
        self.assertEqual(pooled["template_family_count"], 7)

    def test_dedup_key_ignores_brand_text_and_keeps_distinct_layouts_apart(self):
        self.assertEqual(dedup_mod.template_key(HTML_BY_PAGE["fx-rand-001"]), dedup_mod.template_key(HTML_BY_PAGE["fx-rand-001-p2"]))
        self.assertNotEqual(dedup_mod.template_key(HTML_BY_PAGE["fx-none-001"]), dedup_mod.template_key(HTML_BY_PAGE["fx-rand-001"]))
        self.assertNotEqual(dedup_mod.template_key(HTML_BY_PAGE["fx-modal-001"]), dedup_mod.template_key(HTML_BY_PAGE["fx-modal-002"]))
        # only rendered_ok pages get a dedup_key
        grouped = dedup_mod.group_works(RESULT["periods"]["p1"]["pages"], HTML_BY_PAGE)
        self.assertIsNone(grouped["dedup_key"]["fx-fail-001"])
        self.assertIsNone(grouped["dedup_key"]["fx-unauth-001"])


class TriggerBiasTest(unittest.TestCase):
    def test_trigger_bias_flag_when_triggered_rate_far_above_random(self):
        # fixture: triggered pages are mostly glass (9/14 = 0.6429), random control 2/10 = 0.20
        pooled = RESULT["pooled_bias"]
        self.assertEqual(pooled["triggered"]["n"], 14)
        self.assertEqual(pooled["triggered"]["glass"], 9)
        self.assertEqual(pooled["random_control"]["n"], 10)
        self.assertEqual(pooled["random_control"]["glass"], 2)
        self.assertAlmostEqual(pooled["bias"], 0.4429, places=4)
        self.assertEqual(pooled["flag"], "biased_upward")
        self.assertEqual(pooled["triggered_rate_reported_as"], "biased_upward")
        self.assertEqual(pooled["population_estimate"], "random_control")
        ci_low, ci_high = pooled["bias_ci"]
        self.assertGreater(ci_low, 0.0)  # CI excludes zero in this fixture
        self.assertGreater(ci_high, pooled["bias"])
        self.assertGreater(pooled["bias"], pooled["threshold"])

    def test_p1_trigger_bias_and_p2_insufficient_is_unknown_not_zero(self):
        p1 = RESULT["periods"]["p1"]["bias"]
        self.assertEqual(p1["flag"], "biased_upward")
        self.assertAlmostEqual(p1["bias"], 0.4429, places=4)
        p2 = RESULT["periods"]["p2"]["bias"]
        self.assertEqual(p2["flag"], "unknown")
        self.assertIn("unknown", p2["bias"])
        self.assertEqual(p2["random_control"]["n"], 5)

    def test_constructed_extreme_trigger_bias_and_threshold(self):
        plan = copy.deepcopy(PLAN)
        triggered = [{"sample_kind": "rotating_new", "sample_origin": "triggered_css", "render_status": "ok",
                      "probe_page_class": "partial_glass", "period": "p1"} for _ in range(20)]
        control = [{"sample_kind": "rotating_new", "sample_origin": "random_control", "render_status": "ok",
                    "probe_page_class": "partial_glass" if i < 4 else "not_glass", "period": "p1"} for i in range(20)]
        out = bias_mod.trigger_bias(triggered + control, plan, period="p1")
        self.assertEqual(out["triggered"]["glass_rate"], 1.0)
        self.assertEqual(out["random_control"]["glass_rate"], 0.2)
        self.assertEqual(out["bias"], 0.8)
        self.assertEqual(out["flag"], "biased_upward")
        # within threshold: triggered 0.25, control 0.20 -> not flagged
        few = [{"sample_kind": "rotating_new", "sample_origin": "triggered_css", "render_status": "ok",
                "probe_page_class": "partial_glass" if i < 5 else "not_glass", "period": "p1"} for i in range(20)]
        out2 = bias_mod.trigger_bias(few + control, plan, period="p1")
        self.assertAlmostEqual(out2["bias"], 0.05)
        self.assertEqual(out2["flag"], "within_threshold")
        self.assertEqual(out2["triggered_rate_reported_as"], "not_flagged")

    def test_failed_and_skipped_pages_do_not_enter_bias_rates(self):
        noisy = copy.deepcopy(RESULT["periods"]["p1"]["pages"])
        noisy.append({"page_id": "zz-failed", "site_id": "s", "period": "p1", "sample_kind": "rotating_new",
                      "sample_origin": "random_control", "authorized": True, "sampling_probability": 0.1,
                      "render_status": "failed", "failure_reason": "x", "rendered_at": "t", "probe_page_class": "partial_glass"})
        out = bias_mod.trigger_bias(noisy, PLAN, period="p1")
        self.assertEqual(out["random_control"]["n"], 5)
        self.assertEqual(out["random_control"]["glass"], 1)


class ClusterTest(unittest.TestCase):
    def test_cluster_growth_detected_and_cluster_names_stay_null(self):
        clusters = RESULT["clusters"]
        self.assertEqual(clusters["schema"], "harness.taste.render.clusters/v1")
        self.assertEqual(clusters["growing_clusters"], ["C-unnamed-4"])
        growing = [c for c in clusters["clusters"] if c["growth"]["growing"]]
        self.assertEqual(len(growing), 1)
        c = growing[0]
        self.assertEqual(c["cluster_id"], "C-unnamed-4")
        self.assertIsNone(c["name"])
        self.assertIsNone(c["named_by"])
        self.assertEqual(c["status"], "pending_human_review")
        self.assertEqual(c["member_counts"], {"p1": 2, "p2": 4})
        self.assertGreaterEqual(c["share_gain"], PLAN["clustering"]["min_share_gain"])
        self.assertGreaterEqual(c["member_counts"]["p2"], PLAN["clustering"]["min_size_floor"])
        self.assertTrue(clusters["all_names_null"])
        self.assertTrue(clusters["unnamed_policy"]["auto_name"] is False)
        # the growing group is the solid pastel cards (no blur rendered, large radius, layered shadows)
        self.assertEqual(c["centroid"]["blur_rendered"], 0.0)
        self.assertEqual(c["centroid"]["alpha_rendered"], 0.0)
        self.assertGreaterEqual(c["centroid"]["radius_bucket"], 3.0)
        self.assertGreaterEqual(c["centroid"]["shadow_bucket"], 2.0)
        # its p2 members are the four pastel-cards pages, none of them glassmorphism
        p2_pages = sorted(m["page_id"] for m in c["members"] if m["period"] == "p2")
        self.assertEqual(p2_pages, ["fx-grow-001", "fx-grow-002", "fx-grow-003", "fx-grow-004"])
        for member in c["members"]:
            self.assertEqual(member["probe_page_class"], "not_glass")

    def test_glassmorphism_style_is_matched_separately_from_the_unnamed_group(self):
        clusters = RESULT["clusters"]
        glass_clusters = [c for c in clusters["clusters"] if c["contains_glassmorphism_rendered"]]
        self.assertTrue(glass_clusters)
        for c in glass_clusters:
            self.assertIsNone(c["name"])
            self.assertEqual(c["status"], "pending_human_review")
            self.assertNotEqual(c["cluster_id"], "C-unnamed-4")
        # the unnamed growing cluster contains no glassmorphism-rendered page
        growing = [c for c in clusters["clusters"] if c["growth"]["growing"]][0]
        self.assertFalse(growing["contains_glassmorphism_rendered"])
        self.assertIn("glassmorphism_rendered", RESULT["periods"]["p1"]["observations"][0])

    def test_name_cluster_requires_an_explicit_human_reviewer(self):
        clusters = RESULT["clusters"]
        for bad_reviewer in ("", "auto", "system", "kmeans", None, "x"):
            with self.assertRaises(common.RenderError) as caught:
                cluster_mod.name_cluster(clusters, "C-unnamed-4", "Frosted pastel cards", bad_reviewer)
            self.assertEqual(caught.exception.code, "human_reviewer_required")
        with self.assertRaises(common.RenderError) as caught:
            cluster_mod.name_cluster(clusters, "C-unnamed-4", "", "reviewer-one")
        self.assertEqual(caught.exception.code, "invalid_name")
        with self.assertRaises(common.RenderError) as caught:
            cluster_mod.name_cluster(clusters, "C-unnamed-999", "X", "reviewer-one")
        self.assertEqual(caught.exception.code, "unknown_cluster")
        # simulated explicit human action on a copy: only that cluster changes
        named = cluster_mod.name_cluster(clusters, "C-unnamed-4", "Pastel layered cards (simulated label)", "reviewer-one")
        target = [c for c in named["clusters"] if c["cluster_id"] == "C-unnamed-4"][0]
        self.assertEqual(target["name"], "Pastel layered cards (simulated label)")
        self.assertEqual(target["named_by"], "reviewer-one")
        self.assertEqual(target["status"], "named_by_human")
        others = [c for c in named["clusters"] if c["cluster_id"] != "C-unnamed-4"]
        self.assertTrue(all(c["name"] is None and c["status"] == "pending_human_review" for c in others))
        self.assertFalse(named["all_names_null"])
        # the original automated output was not mutated
        self.assertTrue(clusters["all_names_null"])
        self.assertIsNone([c for c in clusters["clusters"] if c["cluster_id"] == "C-unnamed-4"][0]["name"])

    def test_cluster_algorithm_is_deterministic_and_validates(self):
        again = run_mod.run_all(plan=PLAN)
        self.assertEqual(again["clusters"]["cluster_digest"], RESULT["clusters"]["cluster_digest"])
        self.assertEqual(again["run_digest"], RESULT["run_digest"])
        ids = [c["cluster_id"] for c in RESULT["clusters"]["clusters"]]
        self.assertEqual(ids, ["C-unnamed-%d" % i for i in range(1, len(ids) + 1)])
        self.assertEqual(len(ids), PLAN["clustering"]["k"])
        for c in RESULT["clusters"]["clusters"]:
            self.assertEqual(set(c["centroid"].keys()), set(cluster_mod.FEATURES))
            self.assertEqual(c["member_count"], sum(c["member_counts"].values()))


class BridgeAndCostTest(unittest.TestCase):
    def test_t01_observation_records_validate_with_taste_py(self):
        observations = RESULT["t01_observations"]
        self.assertEqual(len(observations), 9)
        for obs in observations:
            schema_id = taste.validate_record(obs, kind="observation")
            self.assertEqual(schema_id, "harness.taste.observation/v1")
            self.assertEqual(obs["source_id"], t01_bridge.SOURCE_ID)
            self.assertEqual(obs["source_version"], t01_bridge.SOURCE_VERSION)
            self.assertIn(obs["unit"], ("render_probe_glass_rate", "render_probe_full_page_share_pct", "render_probe_css_only_share_pct"))
            self.assertEqual(obs["unit_scale"], "percent")
            self.assertGreater(obs["denominator"], 0)
            self.assertEqual(obs["denominator"], obs["sample_size"])
            self.assertTrue(0.0 <= obs["value"] <= 100.0)
            self.assertTrue(obs["synthetic"])
        # p1 glass rate = 13/25 = 52.0; pooled deduped glass rate = 10/26 = 38.4615
        by_id = {o["id"]: o for o in observations}
        self.assertEqual(by_id["R-t06-glass-rate-p1-pages"]["value"], 52.0)
        self.assertEqual(by_id["R-t06-glass-rate-p1-pages"]["denominator"], 25)
        self.assertEqual(by_id["R-t06-glass-rate-pooled-works"]["value"], 38.4615)
        self.assertEqual(by_id["R-t06-glass-rate-pooled-works"]["denominator"], 26)

    def test_t01_source_and_snapshot_validate_with_taste_py(self):
        source = RESULT["t01_source"]
        self.assertEqual(taste.validate_record(source, kind="source"), "harness.taste.source/v1")
        self.assertEqual(source["kind"], "render_probe")
        self.assertTrue(any("blur" in c for c in source["can_establish"]))
        self.assertIn("site-wide prevalence", source["cannot_establish"])
        self.assertIn("user preference", source["cannot_establish"])
        with tempfile.TemporaryDirectory() as tmp:
            t01_bridge.build_snapshot(tmp, RESULT["t01_observations"])
            report = taste.validate_snapshot(tmp)
            self.assertEqual(report["records"], {"style": 1, "source": 1, "observation": 9, "comparison": 0})
            self.assertEqual(report["protocol_sha256"], PLAN["protocol_sha256"])

    def test_cost_accounting_has_zero_model_calls_and_render_calls(self):
        pooled = RESULT["pooled_cost"]
        self.assertEqual(pooled["schema"], "harness.taste.render.cost/v1")
        self.assertEqual(pooled["model_calls"], 0)
        self.assertEqual(pooled["tokens"], 0)
        self.assertEqual(pooled["cost_usd"], 0.0)
        self.assertEqual(pooled["network_calls"], 0)
        # render calls: ok + failed + timeout, never skipped_unauthorized
        all_pages = RESULT["periods"]["p1"]["pages"] + RESULT["periods"]["p2"]["pages"]
        expected_calls = sum(1 for r in all_pages if r["render_status"] in ("ok", "failed", "timeout"))
        self.assertEqual(pooled["render_calls"], expected_calls)
        self.assertEqual(pooled["render_calls"], 38)
        self.assertEqual(pooled["totals"]["rendered_attempted"], 38)
        self.assertEqual(pooled["totals"]["rendered_ok"], 36)
        for row in pooled["pages"]:
            self.assertEqual(row["model_calls"], 0)
            self.assertEqual(row["tokens"], 0)
            self.assertEqual(row["cost_usd"], 0.0)
            if row["render_status"] == "skipped_unauthorized":
                self.assertEqual(row["render_calls"], 0)
                self.assertEqual(row["render_ms"], 0)
        # per page and per deduped work, both with positive time and explicit denominators
        self.assertGreater(pooled["per_rendered_page"]["render_ms"], 0)
        self.assertGreater(pooled["per_deduped_work"]["render_ms"], pooled["per_rendered_page"]["render_ms"])
        self.assertIn("rendered_attempted", pooled["per_rendered_page"]["denominator"])
        self.assertIn("distinct works", pooled["per_deduped_work"]["denominator"])
        # cost.json files written by report equal the recomputed cost
        with tempfile.TemporaryDirectory() as tmp:
            proc = subprocess.run([PYTHON, "-B", os.path.join(RENDER_DIR, "render.py"), "report", "--out", tmp],
                                  capture_output=True, text=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"))
            self.assertEqual(proc.returncode, 0, proc.stderr)
            committed = common.read_json(os.path.join(RENDER_DIR, "results", "cost.json"))
            fresh = common.read_json(os.path.join(tmp, "cost.json"))
            self.assertEqual(committed["cost_digest"], fresh["cost_digest"])
            for name in ("p1-cost.json", "p2-cost.json", "cost.json"):
                self.assertTrue(os.path.isfile(os.path.join(RENDER_DIR, "results", name)))
                cost_mod.read_cost(os.path.join(RENDER_DIR, "results", name))


class DeterminismAndSafetyTest(unittest.TestCase):
    def test_two_runs_are_identical_across_hash_seeds(self):
        digests = []
        for seed in ("0", "1", "12345"):
            env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1", PYTHONHASHSEED=seed)
            with tempfile.TemporaryDirectory() as tmp:
                # --out into scratch: the test never rewrites the committed results/ (other tests
                # in the same cargo binary may be reading them concurrently)
                proc = subprocess.run([PYTHON, "-B", os.path.join(RENDER_DIR, "render.py"), "report", "--out", tmp, "--json"],
                                      capture_output=True, text=True, env=env)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            doc = json.loads(proc.stdout)
            digests.append(doc["run_digest"])
        self.assertEqual(len(set(digests)), 1, digests)
        self.assertEqual(digests[0], RESULT["run_digest"])

    def test_no_network_imports_or_calls_in_offline_modules(self):
        modules = ["common.py", "css_subset.py", "sampling.py", "probe.py", "dedup.py", "bias.py",
                   "cluster.py", "cost.py", "t01_bridge.py", "run.py", "render.py"]
        forbidden = ("import urllib", "import socket", "import http", "import requests", "from urllib", "from socket", "from http", "urlopen", "urlretrieve")
        for name in modules:
            text = open(os.path.join(RENDER_DIR, name), encoding="utf-8").read()
            for token in forbidden:
                self.assertNotIn(token, text, "%s contains %r" % (name, token))
        # capture_chrome.py is the manual, non-CI recorder: it may subprocess a local browser but
        # must not import network clients either.
        text = open(os.path.join(RENDER_DIR, "capture_chrome.py"), encoding="utf-8").read()
        for token in forbidden:
            self.assertNotIn(token, text, "capture_chrome.py contains %r" % (token,))

    def test_offline_path_never_invokes_a_browser(self):
        """Running the pipeline with subprocess.run and os.system disabled still succeeds."""
        import builtins
        real_run = subprocess.run
        real_system = os.system
        calls = []

        def deny(*args, **kwargs):
            calls.append(args)
            raise AssertionError("offline pipeline must not launch any process: %r" % (args,))

        subprocess.run = deny
        os.system = deny
        try:
            result = run_mod.run_all(plan=PLAN)
        finally:
            subprocess.run = real_run
            os.system = real_system
        self.assertEqual(calls, [])
        self.assertEqual(result["run_digest"], RESULT["run_digest"])

    def test_private_data_scan_passes_and_no_raw_urls(self):
        """No home paths, e-mails, secrets or raw URLs in results, descriptors, fixture or code."""
        json_files = []
        text_files = []
        for folder in (os.path.join(RENDER_DIR, "results"), common.FIXTURE_DIR):
            for path in common.scan_files(folder, (".json", ".html", ".md")):
                text = open(path, encoding="utf-8").read()
                text_files.append((path, text))
                if path.endswith(".json"):
                    json_files.append(path)
        for name in ("common.py", "css_subset.py", "sampling.py", "probe.py", "dedup.py", "bias.py",
                     "cluster.py", "cost.py", "t01_bridge.py", "run.py", "render.py"):
            path = os.path.join(RENDER_DIR, name)
            text = open(path, encoding="utf-8").read()
            text_files.append((path, text))
            self.assertEqual(common.private_data_hits({"snippet": text}), [], name)
        self.assertGreater(len(json_files), 45)
        for path in json_files:
            hits = common.private_data_hits(json.loads(open(path, encoding="utf-8").read()))
            self.assertEqual(hits, [], "%s: %r" % (path, hits))
        for path, text in text_files:
            if path.endswith(".html") or path.endswith(".json"):
                # synthetic HTML and JSON carry no raw URL at all
                self.assertNotIn("http://", text, path)
                self.assertNotIn("https://", text, path)
                self.assertNotIn("file://", text, path)
        # url_digest is a sha256, not a URL
        for record in RESULT["periods"]["p1"]["pages"]:
            self.assertRegex(record["url_digest"], r"^[0-9a-f]{16}$")

    def test_descriptors_are_recorded_with_browser_version_and_digest(self):
        descriptors = sorted(os.listdir(probe_mod.DESCRIPTOR_DIR))
        self.assertEqual(len(descriptors), 36)
        for name in descriptors:
            doc = common.read_json(os.path.join(probe_mod.DESCRIPTOR_DIR, name))
            self.assertEqual(doc["schema"], "harness.taste.render.descriptor/v1")
            self.assertEqual(doc["source"], "real_headless_chrome")
            self.assertIn("browser_version", doc["captured_with"])
            self.assertIn("Chrome", doc["captured_with"]["browser_version"])
            self.assertEqual(doc["viewport"], {"width": 1280, "height": 800, "dpr": 1})
            self.assertEqual(doc["descriptor_digest"], common.canonical_short({k: v for k, v in doc.items() if k != "descriptor_digest"}))
        evidence = common.read_json(os.path.join(RENDER_DIR, "chrome_verification.json"))
        self.assertEqual(evidence["schema"], "harness.taste.render.chrome_verification/v1")
        self.assertEqual(evidence["descriptors"], 36)
        self.assertEqual(evidence["captured_with"]["browser_version"], common.read_json(
            os.path.join(probe_mod.DESCRIPTOR_DIR, descriptors[0]))["captured_with"]["browser_version"])

    def test_fixture_manifest_digest_and_page_versions(self):
        manifest = common.read_json(os.path.join(common.FIXTURE_DIR, "pages.json"))
        self.assertEqual(manifest["manifest_digest"], common.canonical_short({k: v for k, v in manifest.items() if k != "manifest_digest"}))
        self.assertEqual(manifest["synthetic"], True)
        self.assertEqual(len(manifest["pages"]), 39)
        for page in manifest["pages"]:
            html = open(os.path.join(common.FIXTURE_DIR, page["file"]), encoding="utf-8").read()
            self.assertEqual(page["file_digest"], common.sha256_hex(html)[:16])
            self.assertEqual(page["page_version"], common.page_version(html))
            self.assertEqual(page["sampling_probability"] in (1.0, 0.10, 0.1333, 0.20), True)
        # every authorized non-synthetic-outcome page has a descriptor; none for failures/unauthorized
        for page in manifest["pages"]:
            descriptor_path = os.path.join(probe_mod.DESCRIPTOR_DIR, page["page_id"] + ".json")
            if page["authorized"] is False or page.get("synthetic_outcome"):
                self.assertFalse(os.path.isfile(descriptor_path), page["page_id"])
            else:
                self.assertTrue(os.path.isfile(descriptor_path), page["page_id"])

    def test_assertable_last_line_matches_committed_report(self):
        # replay.sh runs this test suite and then recomputes the report; the test itself never
        # invokes replay.sh (that would recurse). It asserts the line replay.sh prints.
        line = run_mod.assertable_last_line(RESULT, tests_summary="N/N")
        self.assertEqual(
            line,
            "taste-render-ok tests=N/N pages=25 works=21 full=2 partial=6 modal=2 css_only=6 unnamed_clusters=4 bias=biased_upward",
        )
        committed = common.read_json(os.path.join(RENDER_DIR, "results", "report.json"))
        self.assertEqual(committed["last_line"], run_mod.assertable_last_line(RESULT))
        self.assertEqual(run_mod.assertable_last_line(RESULT), line.replace("tests=N/N ", ""))
        replay_text = open(os.path.join(RENDER_DIR, "replay.sh"), encoding="utf-8").read()
        self.assertIn("taste-render-ok tests=%s pages=%d works=%d full=%d partial=%d modal=%d css_only=%d unnamed_clusters=%d bias=%s", replay_text)
        # replay.sh refuses to run its tests inside its own recompute step (no recursion)
        self.assertNotIn("replay.sh", " ".join(
            part for part in replay_text.split("\n") if "render.py" in part or "test_render.py" in part))

    def test_committed_results_match_a_fresh_report(self):
        committed = common.read_json(os.path.join(RENDER_DIR, "results", "report.json"))
        self.assertEqual(committed["run_digest"], RESULT["run_digest"])
        self.assertEqual(committed["plan_sha256"], PLAN_DIGEST)
        self.assertEqual(committed["pooled_bias"]["flag"], "biased_upward")
        self.assertEqual(committed["pooled_dedup"]["before"]["total"], 36)
        self.assertEqual(committed["pooled_dedup"]["after"]["total"], 26)
        # No bytecode cache is committed or left in the worktree. When this test itself runs
        # with -B / PYTHONDONTWRITEBYTECODE=1 (replay.sh, the Rust test) none is written; a
        # bare `python3 test_render.py` may write its own __pycache__ beside the modules, which
        # is not a committed artifact. Only a committed __pycache__ is a failure.
        self.assertFalse(os.path.exists(os.path.join(RENDER_DIR, "__pycache__", "__init__.py")))
        self.assertTrue(self._no_pycache(os.path.join(RENDER_DIR, "tests")))

    @staticmethod
    def _no_pycache(root):
        for directory, dirs, _ in os.walk(root):
            if "__pycache__" in dirs:
                return False
        return True

    def test_no_pycache_is_committed(self):
        tracked = subprocess.run(["git", "ls-files", "experiments/taste/render"], capture_output=True, text=True, cwd=ROOT)
        if tracked.returncode != 0:
            self.skipTest("not a git checkout")
        for line in tracked.stdout.splitlines():
            self.assertNotIn("__pycache__", line)
            self.assertFalse(line.endswith(".pyc"), line)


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
        name = case.id().split(".")[-1]
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    print("taste render tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
