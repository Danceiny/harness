#!/usr/bin/env python3
"""Tests for Taste RSI T01 (#141): the four frozen record types (style, source, observation,
comparison), glassmorphism aliases/exclusions and Liquid Glass separation, the frozen protocol
hash, canonical snapshot digest stability, split isolation, unit mixing, unknown never zero,
private data refusal, and the replay CLI.

Run: python3 -B experiments/taste/tests/test_taste.py
Prints `ok - <name>` lines and a final `taste tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; no wall clock, no network, no model calls, never
the real ~/.harness.
"""
from __future__ import annotations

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
REPO = os.path.dirname(os.path.dirname(ROOT))
sys.path.insert(0, ROOT)

import taste  # noqa: E402

PUBS = os.path.join(ROOT, "samples", "public")
BROKEN = os.path.join(ROOT, "samples", "broken")
BROKEN_SNAPSHOTS = os.path.join(BROKEN, "snapshots")
PYTHON = sys.executable


def load_public(rel):
    with open(os.path.join(PUBS, rel), encoding="utf-8") as handle:
        return json.load(handle)


def minimize(doc):
    """Copy a valid record, dropping visibility so defaults apply."""
    out = copy.deepcopy(doc)
    out.pop("visibility", None)
    return out


class RecordTypeTest(unittest.TestCase):
    def test_four_schemas_exist_and_are_versioned(self):
        expected = {
            "style.json": "harness.taste.style/v1",
            "source.json": "harness.taste.source/v1",
            "observation.json": "harness.taste.observation/v1",
            "comparison.json": "harness.taste.comparison/v1",
        }
        for filename, schema_id in expected.items():
            path = os.path.join(ROOT, "schemas", filename)
            self.assertTrue(os.path.isfile(path), path)
            doc = json.load(open(path, encoding="utf-8"))
            self.assertEqual(doc["$id"], schema_id)
            self.assertEqual(doc["$schema"], "https://json-schema.org/draft/2020-12/schema")
            self.assertIn("required", doc)

    def test_public_samples_validate_against_schemas(self):
        for rel in (
            "styles/glassmorphism.json",
            "sources/chrome-css-popularity.json",
            "sources/github-search.json",
            "observations/O-css-2024-nov.json",
            "comparisons/C-exp-2024.json",
        ):
            schema_id = taste.validate_file(os.path.join(PUBS, rel))
            self.assertTrue(schema_id.startswith("harness.taste."), schema_id)

    def test_missing_required_field_is_refused(self):
        source = load_public("sources/github-search.json")
        for field in ("authorization_scope", "can_establish", "cannot_establish", "rate_limit"):
            bad = copy.deepcopy(source)
            del bad[field]
            with self.assertRaises(taste.TasteError) as caught:
                taste.validate_record(bad)
            self.assertEqual(caught.exception.code, "invalid_schema", field)

    def test_invalid_schema_version_is_refused(self):
        obs = minimize(load_public("observations/O-css-2024-nov.json"))
        obs["schema"] = "harness.taste.observation/v0"
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(obs)
        self.assertEqual(caught.exception.code, "invalid_schema")

    def test_unknown_schema_id_is_refused(self):
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record({"schema": "harness.taste.nope/v1"})
        self.assertEqual(caught.exception.code, "invalid_schema")

    def test_source_must_say_what_it_cannot_establish(self):
        source = load_public("sources/chrome-css-popularity.json")
        joined = " ".join(source["cannot_establish"]).lower()
        self.assertIn("user preference", joined)
        self.assertIn("website share", joined)
        github = load_public("sources/github-search.json")
        self.assertIn("adoption", " ".join(github["cannot_establish"]).lower())
        self.assertIn("created", github["endpoint"]["query"])

    def test_observation_digest_must_match_payload(self):
        obs = minimize(load_public("observations/O-css-2025-nov.json"))
        obs["content_digest"] = "a" * 64
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(obs)
        self.assertEqual(caught.exception.code, "digest_mismatch")

    def test_observation_accepts_unknown_value_and_denominator_but_not_silence(self):
        obs = minimize(load_public("observations/O-gh-2024-julnov.json"))
        self.assertTrue(taste.is_unknown(obs["denominator"]))
        self.assertTrue(taste.is_unknown(obs["sample_size"]))
        # removing denominator entirely is a schema failure, not silently missing
        no_denom = copy.deepcopy(obs)
        del no_denom["denominator"]
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(no_denom)
        self.assertEqual(caught.exception.code, "invalid_schema")
        # an empty-string unknown reason is refused
        empty_reason = copy.deepcopy(obs)
        empty_reason["denominator"] = {"unknown": ""}
        with self.assertRaises(taste.TasteError):
            taste.validate_record(empty_reason)

    def test_observation_percent_value_must_be_in_range_and_denominator_positive(self):
        obs = minimize(load_public("observations/O-css-2024-nov.json"))
        too_high = copy.deepcopy(obs)
        too_high["value"] = 120
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(too_high)
        self.assertEqual(caught.exception.code, "unit_denominator_mismatch")
        zero_denom = copy.deepcopy(obs)
        zero_denom["denominator"] = 0
        with self.assertRaises(taste.TasteError):
            taste.validate_record(zero_denom)

    def test_comparison_allows_tie_and_abstain(self):
        tie = minimize(load_public("comparisons/C-exp-2025-tie.json"))
        self.assertEqual(taste.validate_record(tie), "harness.taste.comparison/v1")
        self.assertEqual(tie["outcome"]["result"], "tie")
        abstain = load_public("comparisons/C-hold-2026-abstain.json")
        self.assertEqual(taste.validate_record(abstain), "harness.taste.comparison/v1")
        self.assertEqual(abstain["outcome"]["result"], "abstain")
        self.assertTrue(abstain["outcome"]["abstain_reason"])
        # abstain without a reason is refused
        bad = copy.deepcopy(abstain)
        bad["outcome"]["abstain_reason"] = None
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(bad)
        self.assertEqual(caught.exception.code, "invalid_schema")

    def test_comparison_mixed_metric_and_outcome_units_refused(self):
        comp = minimize(load_public("comparisons/C-exp-2024.json"))
        comp["outcome"]["unit"] = "repo_count"
        comp["outcome"]["unit_scale"] = "count"
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(comp)
        self.assertEqual(caught.exception.code, "mixed_units")


STYLES = taste.load_styles()


class GlassmorphismStyleTest(unittest.TestCase):
    STYLES = STYLES

    def test_style_records_validate_and_liquid_glass_is_separate(self):
        self.assertIn("glassmorphism", self.STYLES)
        self.assertIn("liquid-glass", self.STYLES)
        glass = self.STYLES["glassmorphism"]
        liquid = self.STYLES["liquid-glass"]
        self.assertEqual(glass["id"], "glassmorphism")
        self.assertEqual(liquid["id"], "liquid-glass")
        relation = [r for r in glass["related_styles"] if r["id"] == "liquid-glass"][0]
        self.assertEqual(relation["relation"], "separate")
        self.assertNotIn("liquid glass", [a.lower() for a in glass["aliases"]])
        self.assertIn("liquid glass", [e.lower() for e in glass["exclusion_terms"]])

    def test_glassmorphism_aliases_match(self):
        for text in (
            "glassmorphism landing page",
            "a glass morphism dashboard",
            "glassmorphic pricing card",
            "glass UI components",
            "frosted glass effect card",
        ):
            result = taste.classify_style_text(text, self.STYLES)
            self.assertEqual(result["glassmorphism"], "match", text)
            self.assertIn("glassmorphism", result["matched_styles"], text)

    def test_glassmorphism_exclusions_do_not_match(self):
        for text in (
            "glass of water product photo",
            "designer eyeglasses shop",
            "3D glass icon set",
            "tempered glass material research",
            "glassmorphsim typo",
            "iOS 26 Liquid Glass tab bar",
            "frosted glass shower door",
        ):
            result = taste.classify_style_text(text, self.STYLES)
            self.assertNotEqual(result["glassmorphism"], "match", text)
            self.assertNotIn("glassmorphism", result["matched_styles"], text)

    def test_liquid_glass_is_not_counted_as_glassmorphism(self):
        result = taste.classify_style_text("Apple Liquid Glass controls in iOS 26", self.STYLES)
        self.assertEqual(result["liquid-glass"], "match")
        self.assertNotEqual(result["glassmorphism"], "match")
        self.assertEqual(result["matched_styles"], ["liquid-glass"])
        # and a plain glassmorphism text is not counted as liquid glass
        other = taste.classify_style_text("glassmorphism card", self.STYLES)
        self.assertEqual(other["matched_styles"], ["glassmorphism"])

    def test_style_has_css_rendered_and_visual_features(self):
        glass = self.STYLES["glassmorphism"]
        kinds = {f["kind"] for f in glass["features"]}
        self.assertEqual(kinds, {"css_declaration", "rendered_effect", "visual_trait"})
        props = {f.get("css_property") for f in glass["features"] if f["kind"] == "css_declaration"}
        self.assertIn("backdrop-filter", props)
        self.assertIn("background-color", props)
        self.assertIn("border / box-shadow", props)
        rendered = [f for f in glass["features"] if f["kind"] == "rendered_effect"]
        self.assertTrue(rendered)
        self.assertTrue(all(f["proves_rendered_effect"] is True for f in rendered))
        css = [f for f in glass["features"] if f["kind"] == "css_declaration"]
        self.assertTrue(all(f["proves_rendered_effect"] is False for f in css))

    def test_css_declaration_cannot_prove_rendered_effect(self):
        glass = copy.deepcopy(self.STYLES["glassmorphism"])
        glass["features"][0]["proves_rendered_effect"] = True
        self.assertEqual(glass["features"][0]["kind"], "css_declaration")
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(glass)
        self.assertEqual(caught.exception.code, "rendered_effect_unproven")
        broken = json.load(open(os.path.join(BROKEN, "css-proves-rendered.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(broken)
        self.assertEqual(caught.exception.code, "rendered_effect_unproven")

    def test_alias_and_exclusion_cannot_overlap(self):
        glass = copy.deepcopy(self.STYLES["glassmorphism"])
        glass["exclusion_terms"].append("glass UI")
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(glass)
        self.assertEqual(caught.exception.code, "invalid_schema")


class ProtocolTest(unittest.TestCase):
    def test_protocol_is_frozen_and_hashed(self):
        digest = taste.protocol_sha256()
        self.assertEqual(len(digest), 64)
        doc = taste.load_protocol()
        self.assertEqual(doc["protocol_sha256"], digest)

    def test_protocol_freezes_every_required_element(self):
        doc = taste.load_protocol()
        for key in (
            "research_question", "styles", "split", "metrics", "minimum_meaningful_improvement",
            "budget", "stop_conditions", "unknown_state", "authorization", "lookahead", "replay",
        ):
            self.assertIn(key, doc)
        self.assertEqual(doc["schema"], "harness.taste.protocol/v1")
        self.assertEqual(doc["issue"], 141)

    def test_protocol_split_windows_are_frozen_and_ordered(self):
        split = taste.load_protocol()["split"]
        exp = split["by_time"]["exploration"]
        hold = split["by_time"]["holdout"]
        self.assertEqual(exp["from"], "2024-01-01T00:00:00Z")
        self.assertEqual(exp["to"], "2025-12-31T23:59:59Z")
        self.assertEqual(hold["holdout_from"], "2026-01-01T00:00:00Z")
        self.assertEqual(hold["to"], "2026-12-31T23:59:59Z")
        self.assertLessEqual(taste.parse_instant(exp["to"]), taste.parse_instant(hold["holdout_from"]))
        self.assertEqual(split["not_eligible_after"], taste.load_protocol()["freeze"]["freeze_instant"])
        self.assertTrue(split["cross_split_work_refused"])
        self.assertTrue(split["by_work_family"]["exclusive"])

    def test_protocol_mmi_budget_and_stop_conditions_are_frozen(self):
        doc = taste.load_protocol()
        mmi = doc["minimum_meaningful_improvement"]
        self.assertEqual(mmi["primary"]["min_relative_change_pct"], 10.0)
        self.assertEqual(mmi["primary"]["min_absolute_margin"], 0.10)
        self.assertIn("CI crossing zero", mmi["inconclusive_rule"])
        budget = doc["budget"]
        self.assertEqual(budget["offline_replay"]["model_calls"], 0)
        self.assertFalse(budget["paid_model_calls"]["allowed"])
        self.assertTrue(budget["paid_model_calls"]["requires_declared_caps_before_call"])
        stop_ids = {s["id"] for s in doc["stop_conditions"]}
        for expected in ("source_forbidden_403", "budget_exhausted", "empty_sample_no_result", "missing_data_never_zero"):
            self.assertIn(expected, stop_ids)
        self.assertEqual(doc["unknown_state"]["representation"], {"unknown": "reason"})

    def test_editing_the_protocol_changes_its_hash_and_check_fails(self):
        original = taste.protocol_sha256()
        doc = taste.load_protocol()
        changed = copy.deepcopy(doc)
        changed["minimum_meaningful_improvement"]["primary"]["min_relative_change_pct"] = 25.0
        self.assertNotEqual(taste.canonical_digest({k: v for k, v in changed.items() if k != "protocol_sha256"}), original)
        # copy protocol file into a temp dir, modify it, and run `protocol --check` on that copy
        tmp = tempfile.mkdtemp(prefix="taste-proto-")
        try:
            path = os.path.join(tmp, "protocol.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(changed, handle, indent=2, ensure_ascii=False)
            proc = subprocess.run(
                [PYTHON, "-B", os.path.join(ROOT, "taste.py"), "protocol", "--check", "--protocol", path],
                capture_output=True, text=True,
            )
            self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn("protocol_mismatch", proc.stdout)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_protocol_cli_check_passes_on_frozen_file(self):
        proc = subprocess.run(
            [PYTHON, "-B", os.path.join(ROOT, "taste.py"), "protocol", "--check"],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn(taste.protocol_sha256(), proc.stdout)


class SnapshotReplayTest(unittest.TestCase):
    def test_same_snapshot_replays_to_the_same_digest(self):
        first = taste.snapshot_digest(PUBS)
        second = taste.snapshot_digest(PUBS)
        self.assertEqual(first, second)
        self.assertEqual(len(first), 64)
        self.assertEqual(taste.replay_snapshot(PUBS)["digest"], first)

    def test_snapshot_digest_is_stable_across_independent_processes(self):
        runs = []
        for _ in range(2):
            proc = subprocess.run(
                [PYTHON, "-B", os.path.join(ROOT, "taste.py"), "replay", PUBS, "--json"],
                capture_output=True, text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            runs.append(json.loads(proc.stdout))
        self.assertEqual(runs[0]["digest"], runs[1]["digest"])
        self.assertEqual(runs[0]["digest"], taste.snapshot_digest(PUBS))

    def test_snapshot_digest_changes_when_a_record_changes(self):
        tmp = tempfile.mkdtemp(prefix="taste-snap-")
        try:
            copy_dir = os.path.join(tmp, "public")
            shutil.copytree(PUBS, copy_dir)
            before = taste.snapshot_digest(copy_dir)
            obs_path = os.path.join(copy_dir, "observations", "O-css-2024-nov.json")
            obs = json.load(open(obs_path, encoding="utf-8"))
            obs["value"] = 21.6
            with open(obs_path, "w", encoding="utf-8") as handle:
                json.dump(obs, handle, indent=2)
            after = taste.snapshot_digest(copy_dir)
            self.assertNotEqual(before, after)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_canonical_encoding_is_sorted_compact_utf8(self):
        self.assertEqual(taste.canonical_json({"b": 1, "a": "x"}), '{"a":"x","b":1}')
        self.assertEqual(taste.canonical_digest({"b": 1, "a": "x"}), taste.canonical_digest({"a": "x", "b": 1}))

    def test_public_snapshot_validates_and_split_is_clean(self):
        report = taste.validate_snapshot(PUBS)
        self.assertTrue(report["split_ok"])
        self.assertEqual(report["records"], {"style": 2, "source": 4, "observation": 8, "comparison": 4})
        self.assertIn("glassmorphism|share_of_page_loads", taste.replay_snapshot(PUBS)["aggregates"])

    def test_replay_cli_prints_json_report(self):
        proc = subprocess.run(
            [PYTHON, "-B", os.path.join(ROOT, "taste.py"), "replay", PUBS],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["snapshot"], "taste-public-synthetic-2026-12-23")
        self.assertEqual(report["digest_short"], report["digest"][:12])


class RefusalTest(unittest.TestCase):
    def assertRefused(self, directory, code):
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_snapshot(directory)
        self.assertEqual(caught.exception.code, code, caught.exception.message)
        return caught.exception

    def test_future_record_refused(self):
        err = self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "future-collected"), "future_record")
        self.assertIn("as_of", err.message)
        future = json.load(open(os.path.join(BROKEN, "future-observation.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(future)
        self.assertEqual(caught.exception.code, "future_record")

    def test_event_outside_window_and_after_collection_refused(self):
        outside = json.load(open(os.path.join(BROKEN, "event-outside-window.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(outside)
        self.assertEqual(caught.exception.code, "event_outside_window")
        future = json.load(open(os.path.join(BROKEN, "future-observation.json"), encoding="utf-8"))
        # event_at == collected_at but window crosses the freeze instant: refused as future
        future2 = copy.deepcopy(future)
        future2["collected_at"] = "2026-12-23T10:00:00Z"
        future2["event_at"] = "2026-12-22T10:00:00Z"
        future2["window"] = {"start": "2026-12-01T00:00:00Z", "end": "2026-12-31T23:59:59Z"}
        future2["payload"] = dict(future2["payload"], future2_marker=True)
        future2["content_digest"] = taste.canonical_digest(future2["payload"])
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(future2)
        self.assertEqual(caught.exception.code, "future_record")

    def test_same_source_template_across_exploration_and_holdout_refused(self):
        err = self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "cross-split-work"), "cross_split_work")
        self.assertIn("shared-cards", err.message)

    def test_holdout_comparison_referencing_exploration_time_refused(self):
        self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "cross-split-time"), "cross_split_time")
        # an observation window crossing the split boundary is refused too
        obs = minimize(load_public("observations/O-css-2026-nov.json"))
        obs["window"] = {"start": "2025-12-15T00:00:00Z", "end": "2026-01-15T23:59:59Z"}
        obs["event_at"] = "2026-01-15T00:00:00Z"
        obs["collected_at"] = "2026-12-23T10:00:00Z"
        obs["content_digest"] = taste.canonical_digest(obs["payload"])
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(obs)
        self.assertEqual(caught.exception.code, "cross_split_time")

    def test_mixed_units_refused_in_comparison_and_aggregate(self):
        self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "mixed-units"), "mixed_units")
        mixed = json.load(open(os.path.join(BROKEN, "mixed-units-comparison.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(mixed)
        self.assertEqual(caught.exception.code, "mixed_units")
        percent_obs = load_public("observations/O-css-2024-nov.json")
        count_obs = load_public("observations/O-gh-2024-julnov.json")
        with self.assertRaises(taste.TasteError) as caught:
            taste.aggregate_observations([percent_obs, count_obs])
        self.assertEqual(caught.exception.code, "mixed_units")

    def test_digest_mismatch_refused(self):
        bad = json.load(open(os.path.join(BROKEN, "digest-mismatch.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(bad)
        self.assertEqual(caught.exception.code, "digest_mismatch")

    def test_missing_authorization_scope_refused(self):
        bad = json.load(open(os.path.join(BROKEN, "missing-authorization.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(bad)
        self.assertEqual(caught.exception.code, "invalid_schema")
        self.assertIn("authorization_scope", caught.exception.message)

    def test_private_data_in_public_sample_refused(self):
        self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "private-data"), "private_data_in_public")
        bad = json.load(open(os.path.join(BROKEN, "private-data-public.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(bad)
        self.assertEqual(caught.exception.code, "private_data_in_public")
        hits = taste.private_content_hits({"a": "C:\\Users\\alice\\x.txt", "b": "https://u:p@example.com/x", "c": "api_key=abcdef123456"})
        self.assertEqual(len(hits), 3)
        # the same content is allowed in a private record (still refused only if public)
        private = copy.deepcopy(bad)
        private["visibility"] = "private"
        self.assertEqual(taste.validate_record(private), "harness.taste.observation/v1")

    def test_public_record_with_not_allowed_scope_refused(self):
        bad = json.load(open(os.path.join(BROKEN, "public-not-allowed.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(bad)
        self.assertEqual(caught.exception.code, "public_not_allowed")
        source = load_public("sources/github-search.json")
        source["authorization_scope"] = "not_allowed"
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(source)
        self.assertEqual(caught.exception.code, "public_not_allowed")

    def test_unknown_reference_in_comparison_refused(self):
        self.assertRefused(os.path.join(BROKEN_SNAPSHOTS, "unknown-reference"), "unknown_reference")

    def test_empty_sample_reported_as_unknown_not_zero(self):
        report = taste.replay_snapshot(os.path.join(BROKEN_SNAPSHOTS, "empty-sample"))
        self.assertIn("unknown", report["result"])
        self.assertIn("empty_sample", report["result"]["unknown"])
        self.assertEqual(report["aggregates"], {})
        self.assertEqual(taste.aggregate_observations([]), {"unknown": "empty_sample"})
        # a zero sample reported as zero value is refused
        zero_empty = json.load(open(os.path.join(BROKEN, "empty-sample-as-zero.json"), encoding="utf-8"))
        with self.assertRaises(taste.TasteError) as caught:
            taste.validate_record(zero_empty)
        self.assertEqual(caught.exception.code, "empty_sample_zero")

    def test_unknown_value_aggregates_to_unknown_not_zero(self):
        report = taste.replay_snapshot(os.path.join(BROKEN_SNAPSHOTS, "unknown-value"))
        agg = report["aggregates"]["glassmorphism|share_of_page_loads"]
        self.assertIn("unknown", agg)
        self.assertNotIn("median", agg)
        self.assertIn("unknown", report["result"])
        obs = load_public("observations/O-gh-2024-julnov.json")
        self.assertEqual(taste.aggregate_observations([obs])["count"], 1)  # value is a known count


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
    print(f"taste tests: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
