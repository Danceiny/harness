#!/usr/bin/env python3
"""Tests for Taste RSI T08 (#148): isolated personal preference, actual exposure and
professional aesthetic judgment.

Run: python3 -B experiments/taste/preference/tests/test_preference.py
Prints `ok - <name>` lines and a final `taste preference tests: N/N passed` summary.
Standard library only; Python 3.9 compatible; no wall clock (fixed instants passed in), no
network, no model calls, never the real ~/.harness.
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
PREF_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(PREF_DIR)
REPO = os.path.dirname(os.path.dirname(TASTE_DIR))
sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402  (T01, reused unchanged)
from preference import exposure as exposure_mod  # noqa: E402
from preference import model, routing  # noqa: E402
from preference.model import PreferenceError  # noqa: E402
from preference.store import PreferenceStore  # noqa: E402

PYTHON = sys.executable
SCHEMA_DIR = os.path.join(PREF_DIR, "schema")
SAMPLES_DIR = os.path.join(PREF_DIR, "samples")

NOW = "2026-12-01T09:00:00Z"
T0 = "2026-11-01T09:00:00Z"
T1 = "2026-11-08T09:00:00Z"
T2 = "2026-11-15T09:00:00Z"
T3 = "2026-11-22T09:00:00Z"
AUTH_U1 = "auth:u1:test-grant"
AUTH_U2 = "auth:u2:test-grant"
AUTH_PA = "auth:proj-a:test"
AUTH_PB = "auth:proj-b:test"
AUTH_PUB = "auth:public:test"


class StoreCase(unittest.TestCase):
    """A fresh temp-directory store per test; nothing touches the real ~/.harness."""

    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="taste-pref-test-")
        self.store = PreferenceStore(self.root)

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def pref(self, **overrides):
        base = dict(
            subject="glassmorphism",
            kind="explicit_requirement",
            polarity="avoid",
            source={"kind": "user_message", "ref": "msg:test:1"},
            now=T0,
            scope="user",
            owner_id="u1",
            project_id="proj-a",
            scenes=["web_hero"],
            authorization_ref=AUTH_U1,
            acting_user_id="u1",
            acting_project_id="proj-a",
        )
        base.update(overrides)
        return self.store.record_preference(**base)

    def exp(self, **overrides):
        base = dict(
            subject="glassmorphism",
            scene="web_hero",
            shown_at=T1,
            action="shown",
            source={"kind": "shown", "ref": "render:test:1"},
            now=None,
            scope="user",
            owner_id="u1",
            project_id="proj-a",
            authorization_ref=AUTH_U1,
            acting_user_id="u1",
            acting_project_id="proj-a",
            decay={"mode": "exponential", "half_life_days": 1e9},
        )
        base.update(overrides)
        return self.store.record_exposure(**base)

    def assertRefused(self, code, fn, *args, **kwargs):
        with self.assertRaises(PreferenceError) as caught:
            fn(*args, **kwargs)
        self.assertEqual(caught.exception.code, code, caught.exception.message)
        return caught.exception


class SchemaModelTest(unittest.TestCase):
    def test_four_schemas_exist_and_are_versioned(self):
        expected = {
            "preference.json": "harness.taste.preference/v1",
            "exposure.json": "harness.taste.exposure/v1",
            "professional_judgment.json": "harness.taste.professional_judgment/v1",
            "exploration.json": "harness.taste.exploration/v1",
        }
        for filename, schema_id in expected.items():
            path = os.path.join(SCHEMA_DIR, filename)
            self.assertTrue(os.path.isfile(path), path)
            doc = json.load(open(path, encoding="utf-8"))
            self.assertEqual(doc["$id"], schema_id)
            self.assertEqual(doc["$schema"], "https://json-schema.org/draft/2020-12/schema")
            self.assertIn("required", doc)

    def test_preference_schema_requires_all_isolation_and_authorization_fields(self):
        schema = json.load(open(os.path.join(SCHEMA_DIR, "preference.json"), encoding="utf-8"))
        for field in ("kind", "polarity", "source", "scope", "authorized", "created_at", "decay", "revoked", "synthetic"):
            self.assertIn(field, schema["required"], field)
        self.assertEqual(
            schema["properties"]["kind"]["enum"],
            ["explicit_requirement", "task_constraint", "inferred_preference", "project_standard"],
        )
        self.assertEqual(schema["properties"]["scope"]["enum"], ["user", "project", "public_sample"])
        exp_schema = json.load(open(os.path.join(SCHEMA_DIR, "exposure.json"), encoding="utf-8"))
        self.assertEqual(exp_schema["properties"]["action"]["enum"], ["shown", "selected", "modified", "rejected", "generated"])
        for field in ("scene", "shown_at", "action", "counts_as_exposure", "context", "decay", "source"):
            self.assertIn(field, exp_schema["required"], field)

    def test_valid_records_validate_and_bad_schema_version_is_refused(self):
        record = model.make_preference(
            subject="glassmorphism", kind="explicit_requirement", polarity="avoid",
            source={"kind": "test", "ref": "t:1"}, scope="user", owner_id="u1", project_id="proj-a",
            scenes=["web_hero"], authorization_ref=AUTH_U1, created_at=T0,
        )
        self.assertEqual(model.validate_record(record), "harness.taste.preference/v1")
        bad = copy.deepcopy(record)
        bad["schema"] = "harness.taste.preference/v0"
        with self.assertRaises(PreferenceError) as caught:
            model.validate_record(bad)
        self.assertEqual(caught.exception.code, "invalid_schema")

    def test_inferred_preference_without_source_or_confidence_refused(self):
        base = dict(
            subject="brutalism", polarity="prefer", scope="user", owner_id="u1", project_id="proj-a",
            scenes=["web_hero"], authorization_ref=AUTH_U1, now=T0, acting_user_id="u1", acting_project_id="proj-a",
        )
        # no source ref
        with self.assertRaises(PreferenceError) as caught:
            self._store().record_preference(kind="inferred_preference", source={"kind": "inference", "ref": ""}, confidence=0.6, **base)
        self.assertEqual(caught.exception.code, "inferred_without_source")
        # no confidence
        with self.assertRaises(PreferenceError) as caught:
            self._store().record_preference(kind="inferred_preference", source={"kind": "inference", "ref": "inf:1"}, confidence=None, **base)
        self.assertEqual(caught.exception.code, "inferred_without_source")
        # confidence out of range
        for bad_confidence in (-0.1, 1.5):
            with self.assertRaises(PreferenceError) as caught:
                self._store().record_preference(kind="inferred_preference", source={"kind": "inference", "ref": "inf:1"}, confidence=bad_confidence, **base)
            self.assertEqual(caught.exception.code, "confidence_out_of_range")
        # a valid inferred preference carries confidence and exponential decay
        store = self._store()
        good = store.record_preference(
            kind="inferred_preference", source={"kind": "inference", "ref": "inf:1"}, confidence=0.6,
            decay={"mode": "exponential", "half_life_days": 14.0}, **base
        )
        self.assertEqual(good["kind"], "inferred_preference")
        self.assertEqual(good["confidence"], 0.6)
        self.assertEqual(good["decay"]["half_life_days"], 14.0)

    def _store(self):
        root = tempfile.mkdtemp(prefix="taste-pref-test-")
        self.addCleanup(shutil.rmtree, root, True)
        return PreferenceStore(root)

    def test_explicit_requirement_must_not_carry_confidence_or_task_id(self):
        record = model.make_preference(
            subject="glassmorphism", kind="explicit_requirement", polarity="avoid",
            source={"kind": "user_message", "ref": "m:1"}, scope="user", owner_id="u1", project_id="proj-a",
            scenes=["web_hero"], authorization_ref=AUTH_U1, created_at=T0, confidence=0.5,
        )
        with self.assertRaises(PreferenceError) as caught:
            model.validate_record(record)
        self.assertEqual(caught.exception.code, "kind_mismatch")
        task = model.make_preference(
            subject="glassmorphism", kind="task_constraint", polarity="avoid",
            source={"kind": "user_message", "ref": "m:1"}, scope="user", owner_id="u1", project_id="proj-a",
            scenes=["web_hero"], authorization_ref=AUTH_U1, created_at=T0, task_id=None,
        )
        with self.assertRaises(PreferenceError) as caught:
            model.validate_record(task)
        self.assertEqual(caught.exception.code, "kind_mismatch")

    def test_exposure_flag_must_match_action(self):
        with self.assertRaises(PreferenceError) as caught:
            self._store().record_exposure(
                subject="glassmorphism", scene="web_hero", shown_at=T1, action="generated",
                source={"kind": "generation", "ref": "g:1"}, now=T1, scope="user", owner_id="u1",
                project_id="proj-a", authorization_ref=AUTH_U1, counts_as_exposure=True,
                acting_user_id="u1", acting_project_id="proj-a",
            )
        self.assertEqual(caught.exception.code, "exposure_flag_mismatch")
        with self.assertRaises(PreferenceError) as caught:
            self._store().record_exposure(
                subject="glassmorphism", scene="web_hero", shown_at=T1, action="shown",
                source={"kind": "shown", "ref": "s:1"}, now=T1, scope="user", owner_id="u1",
                project_id="proj-a", authorization_ref=AUTH_U1, counts_as_exposure=False,
                acting_user_id="u1", acting_project_id="proj-a",
            )
        self.assertEqual(caught.exception.code, "exposure_flag_mismatch")

    def test_rejected_exposure_needs_a_reason(self):
        with self.assertRaises(PreferenceError) as caught:
            self._store().record_exposure(
                subject="glassmorphism", scene="web_hero", shown_at=T1, action="rejected",
                source={"kind": "rejection", "ref": "r:1"}, now=T1, scope="user", owner_id="u1",
                project_id="proj-a", authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
            )
        self.assertEqual(caught.exception.code, "invalid_schema")


class AuthorizationRefusalTest(StoreCase):
    def test_refuses_unauthorized_preference_write(self):
        self.assertRefused(
            "unauthorized", self.pref, authorized=False, authorization_ref=AUTH_U1,
        )
        self.assertRefused(
            "unauthorized", self.pref, authorized=True, authorization_ref=None,
        )
        self.assertRefused(
            "unauthorized", self.pref, authorized=True, authorization_ref="   ",
        )
        # nothing was stored by any refused call
        self.assertEqual(self.store.read_namespace("user", "u1", "proj-a")["preferences"], [])

    def test_refuses_unauthorized_exposure_write(self):
        self.assertRefused("unauthorized", self.exp, authorized=False, authorization_ref=AUTH_U1)
        self.assertRefused("unauthorized", self.exp, authorized=True, authorization_ref="")
        self.assertEqual(self.store.read_namespace("user", "u1", "proj-a")["exposures"], [])

    def test_unauthorized_brief_reads_only_the_current_call_constraints(self):
        self.pref()
        self.exp()
        self.store.record_preference(
            subject="brutalism", kind="inferred_preference", polarity="avoid",
            source={"kind": "choice", "ref": "c:1"}, now=T0, scope="user", owner_id="u1", project_id="proj-a",
            scenes=["web_hero"], authorization_ref=AUTH_U1, confidence=0.7,
            acting_user_id="u1", acting_project_id="proj-a",
        )
        report = self.store.brief(
            "web_hero", "proj-a", "u1", now=NOW, authorized=False,
            current_constraints=[{"subject": "glassmorphism", "polarity": "avoid", "kind": "explicit_requirement"}],
        )
        self.assertFalse(report["authorized"])
        self.assertFalse(report["read_stored"])
        self.assertEqual(report["stored_preferences_read"], 0)
        # only the current call's constraint; nothing from the store
        self.assertEqual([i["origin"] for i in report["items"]], ["current_call"])
        self.assertEqual(len(report["items"]), 1)
        self.assertEqual(report["items"][0]["scope"], "current_call")
        self.assertEqual(report["sections"]["inferred_preference"], [])
        self.assertEqual(report["sections"]["explicit_requirement"][0]["subject"], "glassmorphism")

    def test_unauthorized_reexplore_refused(self):
        record = self.pref(scenes=["mobile_sheet"])
        self.store.revoke(record["id"], "changed mind", T3, acting_user_id="u1")
        self.assertRefused(
            "unauthorized", self.store.reexplore, "glassmorphism", "mobile_sheet", T3,
            scope="user", owner_id="u1", project_id="proj-a", acting_user_id="u1",
            acting_project_id="proj-a", authorized=False, authorization_ref=AUTH_U1,
        )

    def test_unauthorized_write_leaves_store_untouched_on_disk(self):
        self.pref()
        before = sorted(os.listdir(self.root))
        self.assertRefused("unauthorized", self.pref, subject="something-else", authorized=False, authorization_ref=AUTH_U1)
        after = sorted(os.listdir(self.root))
        self.assertEqual(before, after)


class IsolationTest(StoreCase):
    def test_cross_user_isolation(self):
        # u1's preference
        self.pref()
        # u2 writes their own
        self.store.record_preference(
            subject="glassmorphism", kind="explicit_requirement", polarity="prefer",
            source={"kind": "user_message", "ref": "m:u2:1"}, now=T0, scope="user",
            owner_id="u2", project_id="proj-a", scenes=["web_hero"], authorization_ref=AUTH_U2,
            acting_user_id="u2", acting_project_id="proj-a",
        )
        u1_brief = self.store.brief("web_hero", "proj-a", "u1", now=NOW)
        u2_brief = self.store.brief("web_hero", "proj-a", "u2", now=NOW)
        u1_ids = {i["id"] for i in u1_brief["items"]}
        u2_ids = {i["id"] for i in u2_brief["items"]}
        self.assertTrue(u1_ids)
        self.assertTrue(u2_ids)
        self.assertEqual(u1_ids & u2_ids, set())
        self.assertTrue(all(i["scope"] == "user" for i in u1_brief["items"]))
        self.assertEqual({i["subject"] for i in u1_brief["items"]}, {"glassmorphism"})
        self.assertEqual({i["subject"] for i in u2_brief["items"]}, {"glassmorphism"})
        # u1 cannot write a user-scope record naming u2 while acting as u1
        self.assertRefused(
            "cross_user", self.pref, owner_id="u2", authorization_ref=AUTH_U2,
        )
        # nor read u2's namespace while acting as u1
        self.assertRefused(
            "cross_user", self.store.read_namespace, "user", "u2", "proj-a", acting_user_id="u1",
        )
        # u1 cannot revoke u2's preference
        u2_pref = self.store.read_namespace("user", "u2", "proj-a")["preferences"][0]
        self.assertRefused(
            "cross_user", self.store.revoke, u2_pref["id"], "not mine", T3, scope="user",
            owner_id="u2", project_id="proj-a", acting_user_id="u1",
        )
        # stored namespaces are separate directories
        self.assertTrue(os.path.isdir(os.path.join(self.root, "user", "u1", "proj-a")))
        self.assertTrue(os.path.isdir(os.path.join(self.root, "user", "u2", "proj-a")))

    def test_cross_project_isolation(self):
        # proj-a project standard and u1 preference in proj-a
        self.store.record_preference(
            subject="glassmorphism", kind="project_standard", polarity="prefer",
            source={"kind": "project_standard", "ref": "std:proj-a"}, now=T0, scope="project",
            project_id="proj-a", scenes=["web_hero"], authorization_ref=AUTH_PA, acting_project_id="proj-a",
        )
        self.store.record_preference(
            subject="skeuomorphism", kind="explicit_requirement", polarity="prefer",
            source={"kind": "user_message", "ref": "m:u1:proj-b"}, now=T0, scope="user",
            owner_id="u1", project_id="proj-b", scenes=["web_hero"], authorization_ref=AUTH_U1,
            acting_user_id="u1", acting_project_id="proj-b",
        )
        proj_a_subjects = {i["subject"] for i in self.store.brief("web_hero", "proj-a", "u1", now=NOW)["items"]}
        proj_b_subjects = {i["subject"] for i in self.store.brief("web_hero", "proj-b", "u1", now=NOW)["items"]}
        self.assertIn("glassmorphism", proj_a_subjects)
        self.assertNotIn("skeuomorphism", proj_a_subjects)
        self.assertIn("skeuomorphism", proj_b_subjects)
        self.assertNotIn("glassmorphism", proj_b_subjects)
        # a project-scope record for proj-b cannot be written while acting in proj-a
        self.assertRefused(
            "cross_project", self.store.record_preference, subject="glassmorphism",
            kind="project_standard", polarity="prefer", source={"kind": "project_standard", "ref": "s"},
            now=T0, scope="project", project_id="proj-b", scenes=["web_hero"],
            authorization_ref=AUTH_PB, acting_project_id="proj-a",
        )
        # a user-scope record for proj-b cannot be written from proj-a
        self.assertRefused(
            "cross_project", self.store.record_preference, subject="x", kind="explicit_requirement",
            polarity="prefer", source={"kind": "test", "ref": "t"}, now=T0, scope="user",
            owner_id="u1", project_id="proj-b", scenes=["web_hero"], authorization_ref=AUTH_U1,
            acting_user_id="u1", acting_project_id="proj-a",
        )
        # reading proj-b's namespace from proj-a is refused
        self.assertRefused(
            "cross_project", self.store.read_namespace, "project", "proj-b", "proj-b", acting_project_id="proj-a",
        )

    def test_public_sample_isolation(self):
        public = self.store.record_preference(
            subject="glassmorphism", kind="explicit_requirement", polarity="prefer",
            source={"kind": "project_standard", "ref": "public:guide"}, now=T0, scope="public_sample",
            owner_id="public", project_id=None, scenes=["web_hero"], authorization_ref=AUTH_PUB,
        )
        public_exp = self.store.record_exposure(
            subject="glassmorphism", scene="web_hero", shown_at=T1, action="shown",
            source={"kind": "shown", "ref": "public:render:1"}, now=T1, scope="public_sample",
            owner_id="public", project_id=None, authorization_ref=AUTH_PUB,
        )
        self.assertFalse(public["synthetic"] is None)
        # public sample never appears in a user's or a project's brief
        self.pref()  # a user preference in proj-a
        brief = self.store.brief("web_hero", "proj-a", "u1", now=NOW)
        self.assertTrue(all(i.get("scope") != "public_sample" for i in brief["items"]))
        self.assertEqual([i["id"] for i in brief["items"]], [self.store.read_namespace("user", "u1", "proj-a")["preferences"][0]["id"]])
        # user/project exposures never mix with the public sample namespace
        score_user = self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a")
        score_public = self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="public_sample")
        self.assertEqual(score_user, 0.0)
        self.assertGreater(score_public, 0.0)
        view = self.store.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")
        self.assertEqual(view["exposure_count"], 0)
        self.assertEqual(view["exposure_score"], 0.0)
        self.assertNotIn("public_sample", json.dumps(view["by_namespace"]))
        # public sample must be synthetic and owned by 'public'
        self.assertRefused(
            "cross_scope", self.store.record_preference, subject="glassmorphism",
            kind="explicit_requirement", polarity="prefer", source={"kind": "test", "ref": "t"},
            now=T0, scope="public_sample", owner_id="u1", project_id="proj-a", scenes=["web_hero"],
            authorization_ref=AUTH_PUB, synthetic=True,
        )
        self.assertRefused(
            "public_sample_not_synthetic", model.validate_record,
            model.deep_copy(dict(public, synthetic=False)),
        )
        # a public sample cannot carry a personal source
        self.assertRefused(
            "private_data_in_public", self.store.record_preference, subject="glassmorphism",
            kind="explicit_requirement", polarity="prefer",
            source={"kind": "inbox_feedback", "ref": "inbox:1"}, now=T0, scope="public_sample",
            owner_id="public", project_id=None, scenes=["web_hero"], authorization_ref=AUTH_PUB,
        )
        # private-looking content in a public sample is refused (T01 scanner, reused)
        self.assertRefused(
            "private_data_in_public", self.store.record_preference, subject="glassmorphism",
            kind="project_standard", polarity="prefer",
            source={"kind": "project_standard", "ref": "copied from /Users/alice/private/site.css"},
            now=T0, scope="public_sample", owner_id="public", project_id=None,
            scenes=["web_hero"], authorization_ref=AUTH_PUB, notes="contact alice@private-mail.test",
        )
        # and private-looking content is refused in any private record too
        self.assertRefused(
            "private_data_refused", self.store.record_preference, subject="glassmorphism",
            kind="explicit_requirement", polarity="prefer",
            source={"kind": "test", "ref": "api_key=sk-live-0123456789"}, now=T0, scope="user",
            owner_id="u1", project_id="proj-a", scenes=["web_hero"], authorization_ref=AUTH_U1,
            acting_user_id="u1", acting_project_id="proj-a",
        )

    def test_public_sample_exposure_never_counts_for_a_user(self):
        self.store.record_exposure(
            subject="glassmorphism", scene="web_hero", shown_at=T1, action="shown",
            source={"kind": "shown", "ref": "public:render:1"}, now=T1, scope="public_sample",
            owner_id="public", project_id=None, authorization_ref=AUTH_PUB,
        )
        user_view = self.store.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")
        self.assertEqual(user_view["exposure_score"], 0.0)
        public_score = self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="public_sample")
        self.assertGreater(public_score, 0.0)
        # the public sample is its own namespace; a user/project view refuses to merge it in
        self.assertRefused("invalid_schema", self.store.exposure, "glassmorphism", "web_hero", NOW)


class KindSeparationTest(StoreCase):
    def test_four_kinds_are_stored_separately_and_never_rewritten(self):
        explicit = self.pref(kind="explicit_requirement", scenes=["web_hero"])
        task = self.pref(kind="task_constraint", subject="liquid-glass", task_id="task-1", scenes=["web_hero"])
        standard = self.store.record_preference(
            subject="glassmorphism", kind="project_standard", polarity="prefer",
            source={"kind": "project_standard", "ref": "std:proj-a"}, now=T0, scope="project",
            project_id="proj-a", scenes=["settings_page"], authorization_ref=AUTH_PA,
            acting_project_id="proj-a",
        )
        inferred = self.pref(kind="inferred_preference", subject="brutalism", confidence=0.6,
                             source={"kind": "inference", "ref": "inf:1"})
        kinds = {explicit["kind"], task["kind"], standard["kind"], inferred["kind"]}
        self.assertEqual(kinds, {"explicit_requirement", "task_constraint", "project_standard", "inferred_preference"})
        self.assertEqual(explicit["kind"], "explicit_requirement")
        self.assertIsNone(explicit.get("confidence"))
        self.assertIsNone(explicit.get("task_id"))
        self.assertEqual(task["kind"], "task_constraint")
        self.assertEqual(task["task_id"], "task-1")
        self.assertEqual(standard["kind"], "project_standard")
        self.assertEqual(standard["scope"], "project")
        self.assertEqual(inferred["kind"], "inferred_preference")
        self.assertEqual(inferred["confidence"], 0.6)
        self.assertEqual(inferred["decay"]["mode"], "exponential")
        # each kind lives in its own section of the brief, never merged into another
        brief = self.store.brief("web_hero", "proj-a", "u1", now=NOW, task_id="task-1")
        self.assertEqual([i["kind"] for i in brief["sections"]["explicit_requirement"]], ["explicit_requirement"])
        self.assertEqual([i["kind"] for i in brief["sections"]["task_constraint"]], ["task_constraint"])
        self.assertEqual([i["kind"] for i in brief["sections"]["inferred_preference"]], ["inferred_preference"])
        settings = self.store.brief("settings_page", "proj-a", "u1", now=NOW)
        self.assertEqual([i["kind"] for i in settings["sections"]["project_standard"]], ["project_standard"])
        self.assertEqual(settings["sections"]["explicit_requirement"], [])

    def test_explicit_requirement_is_never_rewritten_as_inferred_and_vice_versa(self):
        explicit = self.pref(kind="explicit_requirement", record_id="P-fixed-slot")
        # reusing the id with inferred kind is refused (never silently rewritten)
        self.assertRefused(
            "kind_mismatch", self.pref, kind="inferred_preference", confidence=0.4,
            source={"kind": "inference", "ref": "inf:2"}, record_id="P-fixed-slot",
        )
        stored = self.store.read_namespace("user", "u1", "proj-a")["preferences"]
        self.assertEqual(len(stored), 1)
        self.assertEqual(stored[0]["kind"], "explicit_requirement")
        self.assertEqual(stored[0]["id"], explicit["id"])
        # an inferred preference is stored with its own id and never overwrites the explicit record
        inferred = self.pref(kind="inferred_preference", confidence=0.4,
                             source={"kind": "inference", "ref": "inf:3"})
        self.assertNotEqual(inferred["id"], explicit["id"])
        kinds = {p["id"]: p["kind"] for p in self.store.read_namespace("user", "u1", "proj-a")["preferences"]}
        self.assertEqual(kinds[explicit["id"]], "explicit_requirement")
        self.assertEqual(kinds[inferred["id"]], "inferred_preference")
        # an inferred observation cannot rewrite an explicit requirement's kind either
        self.assertRefused(
            "kind_mismatch", self.pref, kind="explicit_requirement", record_id=inferred["id"],
        )

    def test_task_constraint_only_applies_to_its_task(self):
        task = self.pref(kind="task_constraint", subject="liquid-glass", task_id="task-1")
        with_task = self.store.brief("web_hero", "proj-a", "u1", now=NOW, task_id="task-1")
        without_task = self.store.brief("web_hero", "proj-a", "u1", now=NOW, task_id="task-2")
        other = self.store.brief("web_hero", "proj-a", "u1", now=NOW)
        self.assertEqual([i["id"] for i in with_task["sections"]["task_constraint"]], [task["id"]])
        self.assertEqual(without_task["sections"]["task_constraint"], [])
        self.assertEqual(other["sections"]["task_constraint"], [])
        self.assertEqual(without_task["excluded"]["other_task"], 1)


class BriefOrderingTest(StoreCase):
    def test_brief_orders_explicit_first_task_second_project_standard_third_inferred_last(self):
        inferred = self.pref(kind="inferred_preference", subject="brutalism", confidence=0.7,
                             source={"kind": "inference", "ref": "inf:1"})
        standard = self.store.record_preference(
            subject="glassmorphism", kind="project_standard", polarity="prefer",
            source={"kind": "project_standard", "ref": "std:proj-a"}, now=T0, scope="project",
            project_id="proj-a", scenes=["web_hero"], authorization_ref=AUTH_PA,
            acting_project_id="proj-a",
        )
        task = self.pref(kind="task_constraint", subject="liquid-glass", task_id="task-1")
        explicit = self.pref(kind="explicit_requirement", subject="glassmorphism", polarity="avoid")
        brief = self.store.brief("web_hero", "proj-a", "u1", now=NOW, task_id="task-1")
        self.assertEqual(brief["order"], ["explicit_requirement", "task_constraint", "project_standard", "inferred_preference"])
        order = [i["kind"] for i in brief["items"]]
        self.assertEqual(order, ["explicit_requirement", "task_constraint", "project_standard", "inferred_preference"])
        self.assertEqual([i["subject"] for i in brief["items"]], ["glassmorphism", "liquid-glass", "glassmorphism", "brutalism"])
        # inferred items carry confidence (base + effective) and decay info
        last = brief["items"][-1]
        self.assertEqual(last["id"], inferred["id"])
        self.assertEqual(last["confidence"], 0.7)
        self.assertIn("effective_confidence", last)
        self.assertLessEqual(last["effective_confidence"], last["confidence"])
        self.assertEqual(last["half_life_days"], 30.0)
        self.assertEqual(last["rejections"], 0)
        # non-inferred kinds carry no confidence
        for item in brief["items"][:-1]:
            self.assertNotIn("confidence", item)
        # every item is labeled with its kind and state
        for item in brief["items"]:
            self.assertIn(item["kind"], brief["sections"])
            self.assertEqual(item["state"], "active")
        self.assertEqual({i["id"] for i in brief["items"]}, {explicit["id"], task["id"], standard["id"], inferred["id"]})

    def test_current_call_constraints_come_first_within_their_kind(self):
        self.pref(kind="explicit_requirement", subject="glassmorphism", polarity="avoid")
        brief = self.store.brief(
            "web_hero", "proj-a", "u1", now=NOW,
            current_constraints=[{"subject": "neubrutalism", "polarity": "prefer", "kind": "explicit_requirement"}],
        )
        explicit = brief["sections"]["explicit_requirement"]
        self.assertEqual(explicit[0]["origin"], "current_call")
        self.assertEqual(explicit[0]["subject"], "neubrutalism")
        self.assertEqual(explicit[1]["origin"], "stored")
        self.assertEqual(explicit[1]["subject"], "glassmorphism")

    def test_brief_only_returns_records_for_the_scene_and_expiry_is_labeled(self):
        self.pref(subject="glassmorphism", scenes=["web_hero"])
        self.pref(subject="brutalism", scenes=["settings_page"])
        hero = self.store.brief("web_hero", "proj-a", "u1", now=NOW)
        self.assertEqual([i["subject"] for i in hero["items"]], ["glassmorphism"])
        settings = self.store.brief("settings_page", "proj-a", "u1", now=NOW)
        self.assertEqual([i["subject"] for i in settings["items"]], ["brutalism"])
        empty = self.store.brief("mobile_sheet", "proj-a", "u1", now=NOW)
        self.assertEqual(empty["items"], [])
        self.assertEqual(empty["excluded"]["other_scene"], 2)
        self.assertIn("expires_at", hero["items"][0])


class ExposureTest(StoreCase):
    def test_generated_but_not_shown_never_counts_as_exposure(self):
        shown = self.exp(subject="glassmorphism", action="shown", shown_at=T1)
        generated = self.exp(subject="glassmorphism", action="generated", shown_at=T2,
                             source={"kind": "generation", "ref": "gen:1"})
        self.assertTrue(shown["counts_as_exposure"])
        self.assertFalse(generated["counts_as_exposure"])
        self.assertEqual(self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a"), 1.0)
        # a store with only generated events has zero exposure
        other_root = tempfile.mkdtemp(prefix="taste-pref-test-")
        self.addCleanup(shutil.rmtree, other_root, True)
        other = PreferenceStore(other_root)
        other.record_exposure(
            subject="glassmorphism", scene="web_hero", shown_at=T1, action="generated",
            source={"kind": "generation", "ref": "gen:2"}, now=T1, scope="user", owner_id="u1",
            project_id="proj-a", authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
        )
        self.assertEqual(other.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a"), 0.0)
        self.assertEqual(other.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")["fatigue"]["status"], "unknown")

    def test_selected_modified_rejected_do_not_add_to_exposure_score(self):
        self.exp(action="selected", shown_at=T1, source={"kind": "choice", "ref": "c:1"})
        self.exp(action="modified", shown_at=T1, source={"kind": "modification", "ref": "m:1"})
        self.exp(action="rejected", shown_at=T1, reason="too busy", source={"kind": "rejection", "ref": "r:1"})
        self.assertEqual(self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a"), 0.0)
        # only shown counts
        self.exp(action="shown", shown_at=T1)
        self.assertEqual(self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a"), 1.0)
        view = self.store.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")
        self.assertEqual(view["exposure_count"], 1)

    def test_exposure_decays_exponentially_with_the_half_life(self):
        self.exp(shown_at=T0, action="shown", decay={"mode": "exponential", "half_life_days": 10.0})
        # 10 days later: weight 0.5
        at_half = self.store.exposure_score("glassmorphism", "web_hero", "2026-11-11T09:00:00Z", scope="user", owner_id="u1", project_id="proj-a")
        self.assertAlmostEqual(at_half, 0.5, places=4)
        # 20 days later: 0.25
        at_double = self.store.exposure_score("glassmorphism", "web_hero", "2026-11-21T09:00:00Z", scope="user", owner_id="u1", project_id="proj-a")
        self.assertAlmostEqual(at_double, 0.25, places=4)
        # at T0: 1.0; and three shown events at the same instant sum to 3.0
        self.exp(shown_at=T0, action="shown", source={"kind": "shown", "ref": "render:2"}, decay={"mode": "exponential", "half_life_days": 10.0})
        self.exp(shown_at=T0, action="shown", source={"kind": "shown", "ref": "render:3"}, decay={"mode": "exponential", "half_life_days": 10.0})
        self.assertAlmostEqual(
            self.store.exposure_score("glassmorphism", "web_hero", T0, scope="user", owner_id="u1", project_id="proj-a"),
            3.0, places=4,
        )

    def test_exposure_is_per_scene(self):
        self.exp(scene="web_hero", shown_at=T1, action="shown")
        self.exp(scene="settings_page", shown_at=T1, action="shown", source={"kind": "shown", "ref": "render:2"})
        self.assertEqual(self.store.exposure_score("glassmorphism", "web_hero", NOW, scope="user", owner_id="u1", project_id="proj-a"), 1.0)
        self.assertEqual(self.store.exposure_score("glassmorphism", "settings_page", NOW, scope="user", owner_id="u1", project_id="proj-a"), 1.0)
        self.assertEqual(self.store.exposure_score("glassmorphism", "mobile_sheet", NOW, scope="user", owner_id="u1", project_id="proj-a"), 0.0)

    def test_no_lookahead_events_after_now_are_ignored(self):
        self.exp(shown_at=T3, action="shown")
        future_check = "2026-11-15T09:00:00Z"
        self.assertEqual(self.store.exposure_score("glassmorphism", "web_hero", future_check, scope="user", owner_id="u1", project_id="proj-a"), 0.0)
        self.assertRefused(
            "future_record", self.exp, shown_at="2026-12-02T00:00:00Z", now=NOW,
        )

    def test_confidence_from_observations(self):
        self.assertEqual(exposure_mod.confidence_from_observations(0), 0.0)
        low = exposure_mod.confidence_from_observations(1)
        mid = exposure_mod.confidence_from_observations(3)
        high = exposure_mod.confidence_from_observations(10)
        self.assertTrue(0.0 < low < mid < high < 1.0)
        self.assertAlmostEqual(mid, 3.0 / 5.0, places=6)

    def test_effective_confidence_decays_and_drops_on_rejection(self):
        pref = self.pref(kind="inferred_preference", subject="brutalism", confidence=0.8,
                         decay={"mode": "exponential", "half_life_days": 10.0, "min_confidence": 0.2})
        # at creation: 0.8
        self.assertAlmostEqual(exposure_mod.effective_confidence(pref, T0), 0.8)
        # after one half-life: 0.4
        self.assertAlmostEqual(exposure_mod.effective_confidence(pref, "2026-11-11T09:00:00Z"), 0.4, places=4)
        # one rejection halves it
        self.assertAlmostEqual(exposure_mod.effective_confidence(pref, T0, rejections=1), 0.4, places=4)
        # a rejection in another namespace is not counted
        self.exp(subject="brutalism", action="rejected", shown_at=T1, reason="nope", source={"kind": "rejection", "ref": "r:u2"},
                 owner_id="u2", authorization_ref=AUTH_U2, acting_user_id="u2", acting_project_id="proj-a")
        self.assertEqual(exposure_mod.rejections_since(pref, self.store.read_namespace("user", "u1", "proj-a")["exposures"], T3), 0)
        # a rejection in the same namespace after the preference was created counts
        self.exp(subject="brutalism", action="rejected", shown_at=T1, reason="nope", source={"kind": "rejection", "ref": "r:u1"})
        events = self.store.read_namespace("user", "u1", "proj-a")["exposures"]
        self.assertEqual(exposure_mod.rejections_since(pref, events, T3), 1)

    def test_second_rejection_after_re_exploration_decays_the_inferred_preference(self):
        pref = self.pref(kind="inferred_preference", subject="brutalism", confidence=0.8,
                         scenes=["web_hero"],
                         decay={"mode": "exponential", "half_life_days": 3650.0, "min_confidence": 0.1})
        self.exp(subject="brutalism", action="rejected", shown_at=T2, reason="too harsh",
                 source={"kind": "rejection", "ref": "r:1"})
        brief1 = self.store.brief("web_hero", "proj-a", "u1", now=T3)
        item1 = [i for i in brief1["sections"]["inferred_preference"] if i["id"] == pref["id"]][0]
        self.assertEqual(item1["rejections"], 1)
        self.assertAlmostEqual(item1["effective_confidence"], 0.4, places=2)
        # re-explore after a revoke + second rejection: confidence drops further
        self.store.revoke(pref["id"], "let it be re-tested", T3, acting_user_id="u1")
        self.store.reexplore("brutalism", "web_hero", T3, scope="user", owner_id="u1", project_id="proj-a",
                             acting_user_id="u1", acting_project_id="proj-a", authorization_ref=AUTH_U1)
        self.exp(subject="brutalism", action="rejected", shown_at=T3, reason="still too harsh",
                 source={"kind": "rejection", "ref": "r:2"})
        events = self.store.read_namespace("user", "u1", "proj-a")["exposures"]
        rejections = exposure_mod.rejections_since(pref, events, T3)
        self.assertEqual(rejections, 2)
        self.assertAlmostEqual(exposure_mod.effective_confidence(pref, T3, rejections), 0.2, places=2)
        self.assertLess(
            exposure_mod.effective_confidence(pref, T3, rejections),
            exposure_mod.effective_confidence(pref, T3, 1),
        )


class ProfessionalJudgmentTest(StoreCase):
    def test_one_rejection_does_not_lower_the_professional_judgment_of_the_work(self):
        judgment = self.store.record_judgment(
            subject="glassmorphism", metric="craft_score", score=78.0,
            judges=["judge:panel-a", "judge:panel-b"], blind=True,
            basis="strong hierarchy and contrast", recorded_at=T0,
            source={"kind": "independent_judge", "ref": "judge:round:1"},
        )
        before = self.store.professional_score("glassmorphism")
        self.assertEqual(before["score"], 78.0)
        self.assertEqual(before["digest"], model.canonical_digest(judgment))
        # the user rejects the work once
        self.exp(action="rejected", shown_at=T1, reason="too much blur", source={"kind": "rejection", "ref": "r:1"})
        after = self.store.professional_score("glassmorphism")
        self.assertEqual(after["score"], 78.0)
        self.assertEqual(after["digest"], before["digest"])
        self.assertEqual(self.store.judgments("glassmorphism")[0]["score"], 78.0)
        # only the user's preference signal changed
        signal = self.store.user_preference_signal("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")
        self.assertEqual(signal["rejection"]["count"], 1)
        self.assertTrue(signal["negative"])
        # a second rejection still leaves the professional score unchanged
        self.exp(action="rejected", shown_at=T2, reason="still too much blur", source={"kind": "rejection", "ref": "r:2"})
        self.assertEqual(self.store.professional_score("glassmorphism")["score"], 78.0)

    def test_professional_score_is_unknown_without_a_judgment_not_zero(self):
        score = self.store.professional_score("neubrutalism")
        self.assertEqual(score, {"unknown": "no_professional_judgment_for_subject"})
        self.assertNotIn("score", score)

    def test_judgment_judges_must_be_independent(self):
        with self.assertRaises(PreferenceError) as caught:
            self.store.record_judgment(
                subject="glassmorphism", metric="craft_score", score=80.0,
                judges=["user:u1"], blind=True, basis="not independent", recorded_at=T0,
                source={"kind": "independent_judge", "ref": "j:1"},
            )
        self.assertEqual(caught.exception.code, "judgment_not_independent")
        with self.assertRaises(PreferenceError) as caught:
            self.store.record_judgment(
                subject="glassmorphism", metric="craft_score", score=80.0,
                judges=["self"], blind=True, basis="not independent", recorded_at=T0,
                source={"kind": "independent_judge", "ref": "j:1"},
            )
        self.assertEqual(caught.exception.code, "judgment_not_independent")


class FatigueTest(StoreCase):
    def test_brand_consistency_is_not_fatigue_by_itself(self):
        # repeated consistent brand styling: many shown exposures, brand_consistent=True
        for index in range(5):
            at = "2026-11-%02dT09:00:00Z" % (10 + index)
            self.exp(subject="brand-system", scene="settings_page", action="shown", shown_at=at,
                     brand_consistent=True, source={"kind": "shown", "ref": "brand:%d" % index})
        view = self.store.exposure("brand-system", "settings_page", NOW, user_id="u1", project_id="proj-a")
        self.assertGreater(view["exposure_score"], 3.0)  # exposure did rise
        fatigue = view["fatigue"]
        self.assertFalse(fatigue["flagged"])
        self.assertEqual(fatigue["status"], "brand_consistent_only")
        self.assertEqual(fatigue["brand_consistent_events"], 5)
        self.assertEqual(fatigue["non_brand_events"], 0)
        self.assertIn("not_fatigue", fatigue["reason"])
        # an explicit rejection on the brand-consistent work also does not flag fatigue
        self.exp(subject="brand-system", scene="settings_page", action="rejected", shown_at=T3,
                 brand_consistent=True, reason="still consistent", source={"kind": "rejection", "ref": "brand:r"})
        fatigue2 = self.store.exposure("brand-system", "settings_page", NOW, user_id="u1", project_id="proj-a")["fatigue"]
        self.assertFalse(fatigue2["flagged"])
        self.assertEqual(fatigue2["status"], "brand_consistent_only")

    def test_exposure_alone_without_rejection_is_not_fatigue(self):
        for index in range(5):
            at = "2026-11-%02dT09:00:00Z" % (10 + index)
            self.exp(subject="glassmorphism", scene="web_hero", action="shown", shown_at=at,
                     source={"kind": "shown", "ref": "render:%d" % index})
        fatigue = self.store.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")["fatigue"]
        self.assertGreater(fatigue["exposure_score"], 3.0)
        self.assertFalse(fatigue["flagged"])
        self.assertEqual(fatigue["status"], "no_explicit_rejection")

    def test_non_brand_exposure_with_rejection_can_flag_fatigue(self):
        for index in range(5):
            at = "2026-11-%02dT09:00:00Z" % (10 + index)
            self.exp(subject="glassmorphism", scene="web_hero", action="shown", shown_at=at,
                     source={"kind": "shown", "ref": "render:%d" % index})
        self.exp(subject="glassmorphism", scene="web_hero", action="rejected", shown_at=T3,
                 reason="seen too often", source={"kind": "rejection", "ref": "r:1"})
        fatigue = self.store.exposure("glassmorphism", "web_hero", NOW, user_id="u1", project_id="proj-a")["fatigue"]
        self.assertTrue(fatigue["flagged"])
        self.assertEqual(fatigue["status"], "fatigued")


class ExpiryRevokeReexploreTest(StoreCase):
    def test_expired_preference_stops_influencing_the_brief(self):
        record = self.pref(kind="explicit_requirement", expires_at="2026-12-05T00:00:00Z")
        # before expiry: included, labeled with expires_at
        before = self.store.brief("web_hero", "proj-a", "u1", now=NOW)
        self.assertEqual([i["id"] for i in before["items"]], [record["id"]])
        self.assertEqual(before["items"][0]["expires_at"], "2026-12-05T00:00:00Z")
        # at/after expiry: excluded immediately
        after = self.store.brief("web_hero", "proj-a", "u1", now="2026-12-05T00:00:00Z")
        self.assertEqual(after["items"], [])
        self.assertEqual(after["excluded"]["expired"], 1)
        later = self.store.brief("web_hero", "proj-a", "u1", now="2027-01-01T00:00:00Z")
        self.assertEqual(later["items"], [])
        # expiry must be later than created_at
        self.assertRefused("expiry_before_created", self.pref, expires_at="2026-10-01T00:00:00Z")

    def test_revoked_preference_stops_influencing_the_brief_immediately(self):
        record = self.pref()
        self.assertEqual(len(self.store.brief("web_hero", "proj-a", "u1", now=NOW)["items"]), 1)
        revoked = self.store.revoke(record["id"], "user changed their mind", T2, acting_user_id="u1")
        self.assertTrue(revoked["revoked"])
        self.assertEqual(revoked["revoked_at"], T2)
        self.assertEqual(revoked["revoked_reason"], "user changed their mind")
        brief = self.store.brief("web_hero", "proj-a", "u1", now=T2)
        self.assertEqual(brief["items"], [])
        self.assertEqual(brief["excluded"]["revoked"], 1)
        # the record stays stored for audit
        stored = self.store.read_namespace("user", "u1", "proj-a")["preferences"]
        self.assertEqual(len(stored), 1)
        self.assertTrue(stored[0]["revoked"])
        # revoking again is idempotent
        self.assertEqual(self.store.revoke(record["id"], "again", T3)["revoked_at"], T2)
        # revoke needs a reason and an existing id
        self.assertRefused("invalid_schema", self.store.revoke, record["id"], "  ", T3)
        self.assertRefused("not_found", self.store.revoke, "P-does-not-exist", "x", T3)

    def test_reexplore_clears_suppression_and_opens_a_low_confidence_exploration_window(self):
        record = self.pref(scenes=["mobile_sheet"])
        self.store.revoke(record["id"], "changed mind", T2, acting_user_id="u1")
        self.assertEqual(self.store.brief("mobile_sheet", "proj-a", "u1", now=T2)["items"], [])
        result = self.store.reexplore(
            "glassmorphism", "mobile_sheet", T2, scope="user", owner_id="u1", project_id="proj-a",
            reason="re-check on mobile sheets", revoked_preference_id=record["id"],
            acting_user_id="u1", acting_project_id="proj-a", authorization_ref=AUTH_U1,
        )
        self.assertEqual(result["cleared_suppression"], [record["id"]])
        window = result["exploration"]
        self.assertEqual(window["subject"], "glassmorphism")
        self.assertEqual(window["scene"], "mobile_sheet")
        self.assertEqual(window["opened_at"], T2)
        self.assertIsNone(window["closed_at"])
        self.assertEqual(window["revoked_preference_id"], record["id"])
        # the next brief still excludes the revoked preference, and lists an exploration candidate
        brief = self.store.brief("mobile_sheet", "proj-a", "u1", now=T2)
        self.assertEqual(brief["items"], [])
        self.assertEqual(brief["excluded"]["revoked"], 1)
        candidates = brief["exploration_candidates"]
        self.assertEqual(len(candidates), 1)
        self.assertEqual(candidates[0]["subject"], "glassmorphism")
        self.assertEqual(candidates[0]["scene"], "mobile_sheet")
        self.assertEqual(candidates[0]["state"], "exploration")
        self.assertEqual(candidates[0]["confidence"], exposure_mod.EXPLORATION_CONFIDENCE)
        self.assertLess(candidates[0]["confidence"], 0.2)  # low confidence, not a strong preference
        self.assertEqual(candidates[0]["exploration_id"], window["id"])
        # another scene is unaffected
        self.assertEqual(self.store.brief("web_hero", "proj-a", "u1", now=T2)["exploration_candidates"], [])

    def test_reexplore_then_show_and_evaluate_again(self):
        record = self.pref(subject="glassmorphism", scenes=["mobile_sheet"])
        self.store.revoke(record["id"], "changed mind", T2, acting_user_id="u1")
        self.store.reexplore("glassmorphism", "mobile_sheet", T2, scope="user", owner_id="u1",
                             project_id="proj-a", acting_user_id="u1", acting_project_id="proj-a",
                             authorization_ref=AUTH_U1)
        # the item can be shown again in the exploration window
        shown = self.exp(subject="glassmorphism", scene="mobile_sheet", action="shown", shown_at=T3,
                         source={"kind": "shown", "ref": "render:reexp:1"})
        self.assertTrue(shown["counts_as_exposure"])
        score = self.store.exposure_score("glassmorphism", "mobile_sheet", T3, scope="user", owner_id="u1", project_id="proj-a")
        self.assertEqual(score, 1.0)
        view = self.store.exposure("glassmorphism", "mobile_sheet", T3, user_id="u1", project_id="proj-a")
        self.assertEqual(len(view["exploration_windows"]), 1)
        # a new rejection after re-exploration is recorded as a negative signal
        self.exp(subject="glassmorphism", scene="mobile_sheet", action="rejected", shown_at=T3,
                 reason="still not right", source={"kind": "rejection", "ref": "r:reexp"})
        signal = self.store.user_preference_signal("glassmorphism", "mobile_sheet", T3, user_id="u1", project_id="proj-a")
        self.assertEqual(signal["rejection"]["count"], 1)
        # and the revoked preference remains out of the brief
        self.assertEqual(self.store.brief("mobile_sheet", "proj-a", "u1", now=T3)["items"], [])

    def test_reexplore_does_not_resurrect_a_decayed_inferred_preference(self):
        pref = self.pref(kind="inferred_preference", subject="brutalism", confidence=0.3,
                         decay={"mode": "exponential", "half_life_days": 1.0, "min_confidence": 0.2})
        # after 5 days: 0.3 * 0.5**5 ~= 0.009 < 0.2 -> decayed
        decayed = self.store.brief("web_hero", "proj-a", "u1", now="2026-11-06T09:00:00Z")
        self.assertEqual(decayed["sections"]["inferred_preference"], [])
        self.assertEqual(decayed["excluded"]["decayed"], 1)
        # re-exploring shows it as an exploration candidate (low confidence), not as an active preference
        self.store.reexplore("brutalism", "web_hero", "2026-11-06T09:00:00Z", scope="user", owner_id="u1",
                             project_id="proj-a", acting_user_id="u1", acting_project_id="proj-a",
                             authorization_ref=AUTH_U1)
        brief = self.store.brief("web_hero", "proj-a", "u1", now="2026-11-06T09:00:00Z")
        self.assertEqual(brief["sections"]["inferred_preference"], [])
        self.assertEqual([c["subject"] for c in brief["exploration_candidates"]], ["brutalism"])
        self.assertEqual(brief["exploration_candidates"][0]["confidence"], exposure_mod.EXPLORATION_CONFIDENCE)

    def test_decayed_inferred_preference_leaves_the_brief(self):
        self.pref(kind="inferred_preference", subject="brutalism", confidence=0.4,
                  decay={"mode": "exponential", "half_life_days": 10.0, "min_confidence": 0.2})
        # immediately: 0.4 active
        active = self.store.brief("web_hero", "proj-a", "u1", now=T0)
        self.assertEqual(len(active["sections"]["inferred_preference"]), 1)
        self.assertAlmostEqual(active["sections"]["inferred_preference"][0]["effective_confidence"], 0.4)
        # after 20 days: 0.4 * 0.25 = 0.1 < 0.2 -> excluded
        decayed = self.store.brief("web_hero", "proj-a", "u1", now="2026-11-21T09:00:00Z")
        self.assertEqual(decayed["sections"]["inferred_preference"], [])
        self.assertEqual(decayed["excluded"]["decayed"], 1)


class RoutingTest(StoreCase):
    def test_route_personal_is_user_scoped_only(self):
        plan = routing.route(
            {"text": "I prefer concise reports", "scope": "personal", "subject": "glassmorphism",
             "polarity": "prefer", "source_ref": "M-8"},
            project_id="proj-a", user_id="u1",
        )
        self.assertEqual(plan["inbox_scope"], "personal")
        self.assertEqual(plan["destination"], "user")
        self.assertTrue(plan["persisted"])
        self.assertEqual(plan["preference_kind"], "explicit_requirement")
        self.assertEqual(plan["scope"], "user")
        self.assertEqual(plan["owner_id"], "u1")
        self.assertEqual(plan["project_id"], "proj-a")
        self.assertIsNone(plan["task_id"])
        self.assertEqual(plan["ttl"], "follows_user")
        # a personal scope without a user is refused
        self.assertRefused("unauthorized", routing.route, {"text": "x", "scope": "personal"}, project_id="proj-a")
        # apply: stored in u1's namespace, never in the project namespace, never for u2
        applied = routing.apply_route(self.store, plan, now=NOW, authorization_ref=AUTH_U1)
        self.assertTrue(applied["stored"])
        self.assertEqual(len(self.store.read_namespace("user", "u1", "proj-a")["preferences"]), 1)
        self.assertEqual(self.store.read_namespace("project", "proj-a", "proj-a")["preferences"], [])
        self.assertEqual(self.store.brief("web_hero", "proj-a", "u2", now=NOW)["items"], [])
        self.assertEqual(len(self.store.brief("web_hero", "proj-a", "u1", now=NOW)["items"]), 1)

    def test_route_task_is_a_task_constraint_for_the_current_brief_only(self):
        plan = routing.route(
            {"text": "for this task use high contrast", "scope": "task", "subject": "glassmorphism",
             "polarity": "prefer", "source_ref": "M-9"},
            project_id="proj-a", user_id="u1", task_id="task-7",
        )
        self.assertEqual(plan["inbox_scope"], "task")
        self.assertEqual(plan["destination"], "task_constraint")
        self.assertFalse(plan["persisted"])
        self.assertEqual(plan["preference_kind"], "task_constraint")
        self.assertIsNone(plan["scope"])
        self.assertEqual(plan["task_id"], "task-7")
        self.assertEqual(plan["ttl"], "current_task_only")
        self.assertEqual(plan["current_brief_constraint"]["kind"], "task_constraint")
        self.assertEqual(plan["current_brief_constraint"]["task_id"], "task-7")
        # apply: never persisted
        applied = routing.apply_route(self.store, plan, now=NOW, authorization_ref=AUTH_U1)
        self.assertFalse(applied["stored"])
        self.assertIsNone(applied["record"])
        self.assertEqual(self.store.namespaces(), [])
        # the current brief includes it as a task_constraint; the next task's brief does not
        brief = self.store.brief(
            "web_hero", "proj-a", "u1", now=NOW, task_id="task-7",
            current_constraints=[plan["current_brief_constraint"]],
        )
        self.assertEqual([i["kind"] for i in brief["sections"]["task_constraint"]], ["task_constraint"])
        next_brief = self.store.brief("web_hero", "proj-a", "u1", now=NOW, task_id="task-8")
        self.assertEqual(next_brief["sections"]["task_constraint"], [])
        # a task-scope item needs a task and a project
        self.assertRefused("invalid_schema", routing.route, {"text": "x", "scope": "task"}, project_id="proj-a")
        self.assertRefused("invalid_schema", routing.route, {"text": "x", "scope": "task", "subject": "glassmorphism"}, project_id="proj-a")
        self.assertRefused("invalid_schema", routing.route, {"text": "x", "scope": "task", "subject": "glassmorphism"}, task_id="task-1")

    def test_route_project_is_a_project_standard_shared_with_the_project(self):
        plan = routing.route(
            {"text": "the project uses glass cards", "scope": "project", "subject": "glassmorphism",
             "polarity": "prefer", "source_ref": "M-10"},
            project_id="proj-a", user_id="u1",
        )
        self.assertEqual(plan["inbox_scope"], "project")
        self.assertEqual(plan["destination"], "project_standard")
        self.assertTrue(plan["persisted"])
        self.assertEqual(plan["preference_kind"], "project_standard")
        self.assertEqual(plan["scope"], "project")
        self.assertEqual(plan["owner_id"], "proj-a")
        self.assertEqual(plan["project_id"], "proj-a")
        self.assertEqual(plan["ttl"], "shared_with_project")
        applied = routing.apply_route(self.store, plan, now=NOW, authorization_ref=AUTH_PA)
        self.assertTrue(applied["stored"])
        self.assertEqual(len(self.store.read_namespace("project", "proj-a", "proj-a")["preferences"]), 1)
        self.assertEqual(self.store.read_namespace("user", "u1", "proj-a")["preferences"], [])
        # shared: both u1 and u2 in proj-a see it; proj-b never does
        for user in ("u1", "u2"):
            b = self.store.brief("web_hero", "proj-a", user, now=NOW)
            self.assertEqual([i["kind"] for i in b["sections"]["project_standard"]], ["project_standard"])
        self.assertEqual(self.store.brief("web_hero", "proj-b", "u1", now=NOW)["sections"]["project_standard"], [])
        self.assertEqual(self.store.brief("web_hero", "proj-b", "u2", now=NOW)["sections"]["project_standard"], [])
        # routing a project-scope item without a project is refused
        self.assertRefused("invalid_schema", routing.route, {"text": "x", "scope": "project", "subject": "glassmorphism"})

    def test_route_with_no_scope_stays_in_the_current_brief_only(self):
        plan = routing.route(
            {"text": "make it pop a bit more", "scope": None, "subject": "glassmorphism",
             "polarity": "prefer", "source_ref": "M-11"},
            project_id="proj-a", user_id="u1", task_id="task-1",
        )
        self.assertEqual(plan["inbox_scope"], "none")
        self.assertEqual(plan["destination"], "current_brief_only")
        self.assertFalse(plan["persisted"])
        self.assertIsNone(plan["preference_kind"])
        self.assertIsNone(plan["scope"])
        self.assertEqual(plan["ttl"], "current_brief_only")
        self.assertEqual(plan["current_brief_constraint"]["kind"], "explicit_requirement")
        applied = routing.apply_route(self.store, plan, now=NOW, authorization_ref=AUTH_U1)
        self.assertFalse(applied["stored"])
        self.assertEqual(self.store.namespaces(), [])
        # an empty string scope is the same as none
        self.assertEqual(routing.normalize_scope(""), "none")
        self.assertEqual(routing.normalize_scope(None), "none")
        # case-insensitive and trimmed
        self.assertEqual(routing.normalize_scope(" Personal "), "personal")
        self.assertEqual(routing.normalize_scope("TASK"), "task")
        # unknown scope is refused
        self.assertRefused("invalid_scope", routing.normalize_scope, "global")

    def test_route_all_four_destinations_are_distinct(self):
        destinations = {}
        for scope in ("personal", "task", "project", None):
            plan = routing.route(
                {"text": "x", "scope": scope, "subject": "glassmorphism", "source_ref": "M-%s" % scope},
                project_id="proj-a", user_id="u1", task_id="task-1",
            )
            destinations[plan["inbox_scope"]] = (plan["destination"], plan["persisted"], plan["preference_kind"])
        self.assertEqual(
            destinations,
            {
                "personal": ("user", True, "explicit_requirement"),
                "task": ("task_constraint", False, "task_constraint"),
                "project": ("project_standard", True, "project_standard"),
                "none": ("current_brief_only", False, None),
            },
        )

    def test_route_project_a_never_appears_in_project_b_brief(self):
        plan_a = routing.route(
            {"text": "proj-a standard", "scope": "project", "subject": "glassmorphism",
             "polarity": "prefer", "source_ref": "M-20"}, project_id="proj-a", user_id="u1",
        )
        routing.apply_route(self.store, plan_a, now=NOW, authorization_ref=AUTH_PA)
        plan_b = routing.route(
            {"text": "proj-b standard", "scope": "project", "subject": "neubrutalism",
             "polarity": "prefer", "source_ref": "M-21"}, project_id="proj-b", user_id="u1",
        )
        routing.apply_route(self.store, plan_b, now=NOW, authorization_ref=AUTH_PB)
        a = [i["subject"] for i in self.store.brief("web_hero", "proj-a", "u1", now=NOW)["sections"]["project_standard"]]
        b = [i["subject"] for i in self.store.brief("web_hero", "proj-b", "u1", now=NOW)["sections"]["project_standard"]]
        self.assertEqual(a, ["glassmorphism"])
        self.assertEqual(b, ["neubrutalism"])


class SampleAndReplayTest(unittest.TestCase):
    def test_synthetic_samples_validate_and_pass_the_private_data_scanner(self):
        # every JSON sample under samples/ validates and contains no private content
        found = 0
        for dirpath, _dirnames, filenames in os.walk(SAMPLES_DIR):
            for name in sorted(filenames):
                if not name.endswith(".json"):
                    continue
                path = os.path.join(dirpath, name)
                found += 1
                doc = json.load(open(path, encoding="utf-8"))
                self.assertEqual(model.private_content_hits(doc), [], path)
                self.assertEqual(model.validate_record(doc), doc["schema"], path)
                self.assertTrue(doc.get("synthetic") is True, path)
                self.assertNotIn("public_sample", json.dumps(doc.get("owner_id")) if doc.get("scope") == "user" else "")
        self.assertGreaterEqual(found, 3)

    def test_samples_contain_no_real_personal_data(self):
        for dirpath, _dirnames, filenames in os.walk(SAMPLES_DIR):
            for name in sorted(filenames):
                path = os.path.join(dirpath, name)
                text = open(path, encoding="utf-8").read()
                for hit in model.private_content_hits(text):
                    self.fail("%s: %s" % (path, hit))
                self.assertNotIn("/Users/", text)
                self.assertNotIn("/home/", text)

    def test_replay_is_deterministic_and_prints_the_assertable_summary(self):
        # `--scenario-only` replays the scenario without re-running this test suite (which would
        # recurse); the full `replay.sh` runs this suite and then the same scenario, and is driven
        # end-to-end by `rust/tests/taste.rs` under `make verify`.
        script = os.path.join(PREF_DIR, "replay.py")
        outputs = []
        for _ in range(2):
            proc = subprocess.run(
                [PYTHON, "-B", script, "--scenario-only"], capture_output=True, text=True,
                env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            outputs.append(proc.stdout)
        last_a = [l for l in outputs[0].splitlines() if l.strip()][-1]
        last_b = [l for l in outputs[1].splitlines() if l.strip()][-1]
        self.assertRegex(last_a, r"^taste-preference-scenario-ok scenarios=\d+ digest=[0-9a-f]{12}$")
        self.assertEqual(last_a, last_b)
        self.assertIn("ok - scenario deterministic store digest=", outputs[0])
        self.assertIn("ok - scenario cli_brief items=", outputs[0])
        # no __pycache__ written anywhere
        for dirpath, dirnames, _files in os.walk(PREF_DIR):
            self.assertNotIn("__pycache__", dirnames, dirpath)

    def test_scenario_sample_script_loads_two_users_two_projects_and_public_sample(self):
        root = tempfile.mkdtemp(prefix="taste-pref-scn-")
        self.addCleanup(shutil.rmtree, root, True)
        proc = subprocess.run(
            [PYTHON, "-B", os.path.join(SAMPLES_DIR, "scenario.py"), root, "--now", NOW],
            capture_output=True, text=True,
            env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        summary = json.loads(proc.stdout)
        self.assertEqual(summary["users"], ["u1", "u2"])
        self.assertEqual(summary["projects"], ["proj-a", "proj-b"])
        store = PreferenceStore(root)
        namespaces = store.namespaces()
        scopes = {(n["scope"], n["owner_id"], n["project_id"]) for n in namespaces}
        self.assertIn(("user", "u1", "proj-a"), scopes)
        self.assertIn(("user", "u1", "proj-b"), scopes)
        self.assertIn(("user", "u2", "proj-a"), scopes)
        self.assertIn(("project", "proj-a", "proj-a"), scopes)
        self.assertIn(("project", "proj-b", "proj-b"), scopes)
        self.assertIn(("public_sample", "public", None), scopes)
        # no personal data in any stored record
        for dirpath, _dirnames, filenames in os.walk(root):
            for name in filenames:
                doc = json.load(open(os.path.join(dirpath, name), encoding="utf-8"))
                self.assertEqual(model.private_content_hits(doc), [], os.path.join(dirpath, name))

    def test_t01_records_remain_compatible_and_reusable(self):
        # T01's validator and digest helpers still pass on the frozen public snapshot
        report = taste.validate_snapshot(os.path.join(TASTE_DIR, "samples", "public"))
        self.assertEqual(report["records"]["style"], 2)
        self.assertTrue(report["split_ok"])
        # a T08 comparison can cite a T01 observation digest
        obs_path = os.path.join(TASTE_DIR, "samples", "public", "observations", "O-css-2026-nov.json")
        obs = json.load(open(obs_path, encoding="utf-8"))
        digest = model.canonical_digest(obs)
        self.assertEqual(len(digest), 64)
        self.assertEqual(digest, taste.canonical_digest(obs))
        # T01's private-content scanner is the same function object reused by T08
        self.assertIs(model.private_content_hits, taste.private_content_hits)
        self.assertIs(model.unknown, taste.unknown)


class CliTest(unittest.TestCase):
    PRE = os.path.join(PREF_DIR, "pref.py")

    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="taste-pref-cli-")
        self.addCleanup(shutil.rmtree, self.root, True)

    def run_cli(self, *args):
        return subprocess.run(
            [PYTHON, "-B", self.PRE] + list(args),
            capture_output=True, text=True,
            env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
        )

    def test_cli_record_brief_exposure_and_errors(self):
        proc = self.run_cli(
            "record-preference", "--store", self.root, "--now", T0, "--json",
            "--subject", "glassmorphism", "--kind", "explicit_requirement", "--polarity", "avoid",
            "--source-kind", "user_message", "--source-ref", "msg:cli:1", "--scene", "web_hero",
            "--scope", "user", "--owner", "u1", "--project", "proj-a",
            "--authorization-ref", AUTH_U1, "--acting-user", "u1", "--acting-project", "proj-a",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        record = json.loads(proc.stdout)
        self.assertEqual(record["kind"], "explicit_requirement")
        # unauthorized write refused with a named code
        proc = self.run_cli(
            "record-preference", "--store", self.root, "--now", T0,
            "--subject", "glassmorphism", "--kind", "explicit_requirement",
            "--source-ref", "msg:cli:2", "--scope", "user", "--owner", "u1", "--project", "proj-a",
            "--unauthorized", "--authorization-ref", AUTH_U1,
        )
        self.assertEqual(proc.returncode, 1)
        self.assertIn("unauthorized", proc.stdout)
        # exposure
        proc = self.run_cli(
            "record-exposure", "--store", self.root, "--now", T1, "--subject", "glassmorphism",
            "--scene", "web_hero", "--action", "shown", "--shown-at", T1,
            "--source-ref", "render:cli:1", "--scope", "user", "--owner", "u1", "--project", "proj-a",
            "--authorization-ref", AUTH_U1, "--acting-user", "u1", "--acting-project", "proj-a",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        # brief
        proc = self.run_cli(
            "brief", "--store", self.root, "--now", NOW, "--scene", "web_hero",
            "--project", "proj-a", "--user", "u1", "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        brief = json.loads(proc.stdout)
        self.assertEqual([i["kind"] for i in brief["items"]], ["explicit_requirement"])
        # exposure subcommand
        proc = self.run_cli(
            "exposure", "--store", self.root, "--now", NOW, "--subject", "glassmorphism",
            "--scene", "web_hero", "--user", "u1", "--project", "proj-a", "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        view = json.loads(proc.stdout)
        self.assertAlmostEqual(view["exposure_score"], 0.5 ** (23 / 30.0), places=4)
        # route subcommand with apply
        proc = self.run_cli(
            "route", "--store", self.root, "--now", NOW, "--inbox-scope", "project",
            "--subject", "glassmorphism", "--source-ref", "M-100", "--project", "proj-a",
            "--user", "u1", "--apply", "--authorization-ref", AUTH_PA, "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr + proc.stdout)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        routed = json.loads(proc.stdout)
        self.assertEqual(routed["plan"]["destination"], "project_standard")
        self.assertTrue(routed["applied"]["stored"])
        # route without a scope is not persisted
        proc = self.run_cli(
            "route", "--store", self.root, "--now", NOW, "--subject", "glassmorphism",
            "--source-ref", "M-101", "--project", "proj-a", "--user", "u1", "--apply", "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        routed = json.loads(proc.stdout)
        self.assertEqual(routed["plan"]["destination"], "current_brief_only")
        self.assertFalse(routed["store_touched"])

    def test_cli_revoke_reexplore_and_validate(self):
        proc = self.run_cli(
            "record-preference", "--store", self.root, "--now", T0, "--json",
            "--subject", "glassmorphism", "--kind", "explicit_requirement", "--polarity", "avoid",
            "--source-ref", "msg:cli:3", "--scene", "mobile_sheet", "--scope", "user",
            "--owner", "u1", "--project", "proj-a", "--authorization-ref", AUTH_U1,
            "--acting-user", "u1", "--acting-project", "proj-a",
        )
        record = json.loads(proc.stdout)
        proc = self.run_cli(
            "revoke", "--store", self.root, "--now", T2, "--id", record["id"],
            "--reason", "changed mind", "--acting-user", "u1", "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(json.loads(proc.stdout)["revoked"])
        proc = self.run_cli(
            "reexplore", "--store", self.root, "--now", T2, "--subject", "glassmorphism",
            "--scene", "mobile_sheet", "--owner", "u1", "--project", "proj-a",
            "--acting-user", "u1", "--acting-project", "proj-a", "--authorization-ref", AUTH_U1, "--json",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        result = json.loads(proc.stdout)
        self.assertEqual(result["cleared_suppression"], [record["id"]])
        proc = self.run_cli(
            "brief", "--store", self.root, "--now", T2, "--scene", "mobile_sheet",
            "--project", "proj-a", "--user", "u1", "--json",
        )
        brief = json.loads(proc.stdout)
        self.assertEqual(brief["items"], [])
        self.assertEqual([c["subject"] for c in brief["exploration_candidates"]], ["glassmorphism"])
        # validate a sample file
        sample = os.path.join(SAMPLES_DIR, "preferences", "P-explicit-avoid-glassmorphism.json")
        proc = self.run_cli("validate", sample)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("harness.taste.preference/v1", proc.stdout)

    def test_cli_refuses_real_harness_home_as_store(self):
        harness_home = os.path.join(os.path.expanduser("~"), ".harness")
        proc = self.run_cli(
            "brief", "--store", harness_home, "--now", NOW, "--scene", "web_hero",
            "--project", "proj-a", "--user", "u1", "--json",
        )
        self.assertEqual(proc.returncode, 1)
        self.assertIn("unsafe_store_root", proc.stdout)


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
    print(f"taste preference tests: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
