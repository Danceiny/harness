#!/usr/bin/env python3
"""Tests for ORG-X1 (#159): the versioned Org Pack bundle — export with exclusions, import into an
empty workspace, replay of the regression cases, tamper refusal, version-conflict refusal,
idempotent re-import, and the sensitive-content scan.

Run: python3 experiments/org-x1/tests/test_org_x1.py
Prints `ok - <name>` lines and a final `orgx1 tests: N/N passed` summary.
Standard library only; no network; no model calls; never the real home. When HARNESS_BIN (or
target/debug/harness) exists, the replay runs through the binary's `harness prove`; otherwise it
runs the check commands directly.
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
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.append(str(ROOT.parent))

import fixture_org  # noqa: E402
import pack as orgpack  # noqa: E402
import pilot as orgpilot  # noqa: E402
import sensitive  # noqa: E402
from side_by_side import side_by_side  # noqa: E402

BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
HAS_BINARY = os.path.isfile(BINARY) and os.access(BINARY, os.X_OK)


def tree_digest(root):
    return orgpack.state_digest(root)[0]


class ExportTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="orgx1-test-"))
        self.home, self.meta = fixture_org.make_org_home(self.tmp / "org-home")
        self.out = self.tmp / "out" / "pack.json"

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_export_includes_only_the_four_approved_assets(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        self.assertEqual(bundle["schema"], "harness.orgx1.pack/v1")
        assets = sorted(row["asset"] for row in bundle["manifest"]["included"])
        self.assertEqual(
            assets,
            ["acceptance/release-second-review.md", "checks/review-check.sh", "regression/cases.json", "rules/release-second-review.json"],
        )
        self.assertEqual(sorted(bundle["items"]), ["items/" + a for a in assets])
        self.assertTrue(self.out.is_file())

    def test_question_archive_is_excluded_as_one_opaque_directory(self):
        archive = self.home / "engineers/mira/distillation"
        for name in ("obelisk-recall/private-scope.json", "gate-home/private-scope/private-message.json"):
            path = archive.parent / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("private-material", encoding="utf-8")
        for name in ("keys/private-scope.json", "local/private-scope/records/private-message.box"):
            path = archive / name
            path.parent.mkdir(parents=True)
            path.write_text("private-material", encoding="utf-8")
        bundle = orgpack.export_bundle(self.home, self.out)
        paths = [row["path"] for row in bundle["manifest"]["excluded"]]
        for folder in ("distillation", "obelisk-recall", "gate-home"):
            self.assertEqual(paths.count(f"engineers/mira/{folder}/"), 1)
        for secret in ("private-scope", "private-message", "private-material"):
            self.assertNotIn(secret, self.out.read_text(encoding="utf-8"))

    def test_gate_home_hides_session_paths_without_changing_approved_items(self):
        before = orgpack.export_bundle(self.home, self.out)
        pointers = self.home / "engineers/mira/gate-home/private-checkout"
        pointers.mkdir(parents=True)
        for session in ("private-session-a", "private-session-b"):
            (pointers / (session + ".json")).write_text("private-machine-path", encoding="utf-8")
        other = self.home / "docs/gate-home"
        other.mkdir(parents=True)
        (other / "note.md").write_text("unapproved", encoding="utf-8")
        after = orgpack.export_bundle(self.home, self.out)
        self.assertEqual(after["items"], before["items"])
        rows = after["manifest"]["excluded"]
        self.assertEqual(
            [(r["path"], r["class"]) for r in rows if "gate-home" in r["path"]],
            [("docs/gate-home/note.md", "outside-assets"), ("engineers/mira/gate-home/", "runtime")],
        )
        for marker in ("private-checkout", "private-session", "private-machine-path"):
            self.assertNotIn(marker, self.out.read_text(encoding="utf-8"))

    def test_every_included_item_carries_a_matching_sha256(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        for row in bundle["manifest"]["included"]:
            text = bundle["items"][row["path"]]
            self.assertEqual(row["sha256"], orgpack.sha256_bytes(text.encode("utf-8")))
            self.assertEqual(row["bytes"], len(text.encode("utf-8")))
            self.assertTrue(row["approved"])
            self.assertTrue(row["kind"])

    def test_manifest_records_identity_provenance_conditions_maintainer_revocation(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        manifest = bundle["manifest"]
        self.assertEqual(manifest["id"], fixture_org.PACK_ID)
        self.assertEqual(manifest["version"], fixture_org.PACK_VERSION)
        self.assertEqual(manifest["source_org"], fixture_org.ORG)
        self.assertTrue(manifest["conditions"]["applies_when"])
        self.assertEqual(manifest["maintainer"]["name"], "maren")
        self.assertEqual(manifest["maintainer"]["org"], fixture_org.ORG)
        self.assertTrue(manifest["revocation"]["method"])
        self.assertTrue(manifest["revocation"]["requires_human"])
        self.assertEqual(manifest["approved_by"], "maren (release owner, starling-press)")

    def test_default_exclusions_cover_raw_logs_customer_data_credentials_authorizations_old_verdicts(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        by_class = bundle["manifest"]["counts"]["excluded_by_class"]
        for cls in ("raw-logs", "customer-data", "credentials", "authorizations", "old-pass-verdicts"):
            self.assertIn(cls, by_class, "no file excluded under %s" % cls)
            self.assertGreater(by_class[cls], 0)
        for row in bundle["manifest"]["excluded"]:
            self.assertTrue(row["reason"].strip(), "excluded row without a reason: %r" % row)
            self.assertTrue(row["path"].strip())
        paths = {row["path"]: row["class"] for row in bundle["manifest"]["excluded"]}
        self.assertEqual(paths["customers/customers.csv"], "customer-data")
        self.assertEqual(paths["credentials/prod-credentials.json"], "credentials")
        self.assertEqual(paths["credentials/api-token.txt"], "credentials")
        self.assertEqual(paths["authorizations/grants.json"], "authorizations")
        self.assertEqual(paths["engineers/mira/auth.json"], "authorizations")
        self.assertEqual(paths["engineers/mira/evidence/starling-notes/2026-12-25/E-20261225-000001/output.log"], "raw-logs")
        self.assertEqual(paths["engineers/mira/evidence/starling-notes/2026-12-25/E-20261225-000001/meta.json"], "raw-logs")
        self.assertEqual(paths["raw/publish-1.5.0.log"], "raw-logs")
        self.assertEqual(paths["results/old-verdict.json"], "old-pass-verdicts")
        self.assertEqual(paths["verdicts/release-1.5.0-pass.json"], "old-pass-verdicts")
        self.assertEqual(paths["engineers/mira/tasks/T-starling-notes-20261225-publish-release-1-5-0/task.json"], "old-pass-verdicts")

    def test_unapproved_asset_is_excluded_with_its_reason_and_never_exported(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        rows = {row["path"]: row for row in bundle["manifest"]["excluded"]}
        self.assertIn("org-pack/rules/release-brevity-draft.md", rows)
        self.assertEqual(rows["org-pack/rules/release-brevity-draft.md"]["class"], "not-approved")
        self.assertNotIn("items/rules/release-brevity-draft.md", bundle["items"])

    def test_asset_changed_after_approval_is_refused_by_exclusion(self):
        changed = self.tmp / "changed-home"
        shutil.copytree(self.home, changed)
        (changed / "org-pack" / "checks" / "review-check.sh").write_text("# changed after approval\n", encoding="utf-8")
        bundle = orgpack.export_bundle(changed, self.out)
        rows = {row["path"]: row for row in bundle["manifest"]["excluded"]}
        self.assertEqual(rows["org-pack/checks/review-check.sh"]["class"], "approval-digest-mismatch")
        self.assertNotIn("items/checks/review-check.sh", bundle["items"])
        self.assertEqual(len(bundle["manifest"]["included"]), 3)

    def test_sensitive_content_in_the_payload_refuses_the_export_without_echoing_the_value(self):
        bad = self.tmp / "sensitive-home"
        shutil.copytree(self.home, bad)
        target = bad / "org-pack" / "acceptance" / "release-second-review.md"
        target.write_text(target.read_text(encoding="utf-8") + "\nPhone the desk on 13900001111.\n", encoding="utf-8")
        meta = json.loads((bad / "org-pack" / "pack.json").read_text(encoding="utf-8"))
        meta["approval"]["items"]["acceptance/release-second-review.md"] = orgpack.sha256_file(target)
        (bad / "org-pack" / "pack.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
        out = self.tmp / "out" / "sensitive.json"
        with self.assertRaises(orgpack.SensitiveRefusal) as caught:
            orgpack.export_bundle(bad, out)
        findings = caught.exception.findings
        self.assertTrue(any(f["pattern"] == "cn-phone" for f in findings), findings)
        self.assertTrue(any(f["place"].startswith("items/acceptance/release-second-review.md line ") for f in findings), findings)
        self.assertNotIn("13900001111", json.dumps(findings))
        self.assertFalse(out.exists(), "a refused export must not write a bundle")

    def test_bundle_carries_no_excluded_content(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        raw = self.out.read_text(encoding="utf-8")
        for needle in ["C-1042", "acme@example.com", "tok_live_9f3c2a1b4d5e6f708192a3b4c5d6e7f8", "replayed_at_source",
                       "WARN second review missing", '"granted_by"', "STARLING-PRIVATE", "raw log line"]:
            self.assertNotIn(needle, raw, "excluded content leaked into the bundle: %s" % needle)

    def test_bundle_digest_changes_when_identity_changes_and_not_when_exclusions_change(self):
        bundle = orgpack.export_bundle(self.home, self.out)
        same = copy.deepcopy(bundle)
        same["manifest"]["excluded"].append({"path": "x", "class": "raw-logs", "reason": "extra"})
        self.assertEqual(orgpack.bundle_digest(same), bundle["digest"])
        other = copy.deepcopy(bundle)
        other["manifest"]["version"] = "9.9.9"
        self.assertNotEqual(orgpack.bundle_digest(other), bundle["digest"])
        other2 = copy.deepcopy(bundle)
        other2["items"]["items/checks/review-check.sh"] += "# x\n"
        self.assertNotEqual(orgpack.bundle_digest(other2), bundle["digest"])


class VerifyBundleTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="orgx1-test-"))
        self.home, _ = fixture_org.make_org_home(self.tmp / "org-home")
        self.bundle = orgpack.export_bundle(self.home, self.tmp / "bundle.json")

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_pristine_bundle_has_no_problems(self):
        self.assertEqual(orgpack.verify_bundle(self.bundle), [])

    def test_item_content_change_is_a_digest_mismatch(self):
        bad = copy.deepcopy(self.bundle)
        bad["items"]["items/checks/review-check.sh"] += "\n# tampered\n"
        problems = orgpack.verify_bundle(bad)
        self.assertTrue(any("digest mismatch" in p and "review-check.sh" in p for p in problems), problems)
        self.assertTrue(any("bundle digest mismatch" in p for p in problems), problems)

    def test_manifest_change_is_a_bundle_digest_mismatch(self):
        for key, value in (("version", "1.0.1"), ("source_org", "other-org"), ("maintainer", {"name": "x"}), ("revocation", {"method": "nothing"})):
            bad = copy.deepcopy(self.bundle)
            bad["manifest"][key] = value
            problems = orgpack.verify_bundle(bad)
            self.assertTrue(any("bundle digest mismatch" in p for p in problems), (key, problems))

    def test_removed_or_extra_item_is_refused(self):
        removed = copy.deepcopy(self.bundle)
        removed["items"].pop("items/rules/release-second-review.json")
        self.assertTrue(any("differ" in p for p in orgpack.verify_bundle(removed)))
        extra = copy.deepcopy(self.bundle)
        extra["items"]["items/extra/file.txt"] = "hello"
        self.assertTrue(any("differ" in p for p in orgpack.verify_bundle(extra)))

    def test_missing_provenance_field_is_refused(self):
        for key in ("id", "version", "source_org", "conditions", "maintainer", "revocation"):
            bad = copy.deepcopy(self.bundle)
            bad["manifest"].pop(key)
            bad["digest"] = orgpack.bundle_digest(bad)
            problems = orgpack.verify_bundle(bad)
            self.assertTrue(any(key in p for p in problems), (key, problems))

    def test_wrong_schema_is_refused(self):
        bad = copy.deepcopy(self.bundle)
        bad["schema"] = "something-else"
        self.assertTrue(any("schema" in p for p in orgpack.verify_bundle(bad)))


class ImportTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="orgx1-test-"))
        self.home, _ = fixture_org.make_org_home(self.tmp / "org-home")
        self.bundle_path = self.tmp / "bundle.json"
        self.bundle = orgpack.export_bundle(self.home, self.bundle_path)
        self.ws = self.tmp / "workspace"
        self.binary = BINARY if HAS_BINARY else None

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_import_into_an_empty_workspace_installs_and_replays_every_case(self):
        report = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["action"], "imported")
        self.assertEqual(report["problems"], [])
        self.assertTrue(report["replay_ok"], report["replayed"])
        self.assertEqual(len(report["replayed"]), 12)
        for row in report["replayed"]:
            self.assertEqual(row["expected_exit"], row["exit"], row)
            self.assertTrue(row["passed"], row)
            if self.binary:
                self.assertEqual(row["runner"], "harness-prove")
                self.assertTrue(row["evidence"].startswith("E-"), row)
                self.assertTrue(row["proved"], row)
            else:
                self.assertEqual(row["runner"], "direct")
        # expected verdicts: both allows and blocks occur (no vacuous pass)
        exits = [row["exit"] for row in report["replayed"]]
        self.assertIn(0, exits)
        self.assertIn(1, exits)
        target = orgpack.installed_dir(self.ws, fixture_org.PACK_ID)
        self.assertTrue((target / "manifest.json").is_file())
        self.assertTrue((target / "items" / "checks" / "review-check.sh").is_file())
        installed = json.loads((target / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(installed["version"], fixture_org.PACK_VERSION)
        self.assertEqual(installed["digest"], self.bundle["digest"])
        self.assertEqual(installed["source_org"], fixture_org.ORG)
        self.assertEqual(installed["maintainer"]["name"], "maren")
        self.assertTrue(installed["revocation"]["method"])

    def test_second_import_is_a_noop_with_the_same_state_digest(self):
        first = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        before = tree_digest(self.ws)
        second = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        self.assertTrue(second["ok"], second)
        self.assertEqual(second["action"], "noop")
        self.assertEqual(second["state_digest"], first["state_digest"])
        self.assertEqual(tree_digest(self.ws), before)
        third = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        self.assertEqual(third["action"], "noop")
        self.assertEqual(third["state_digest"], first["state_digest"])
        self.assertTrue(third["replay_ok"])

    def test_tampered_item_is_refused_and_the_installed_tree_is_unchanged(self):
        first = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        before = tree_digest(self.ws)
        bad = copy.deepcopy(self.bundle)
        bad["items"]["items/checks/review-check.sh"] += "\nexit 0 # tampered\n"
        bad_path = self.tmp / "tampered.json"
        bad_path.write_text(json.dumps(bad, indent=2), encoding="utf-8")
        report = orgpack.import_bundle(bad_path, self.ws, binary=self.binary)
        self.assertFalse(report["ok"])
        self.assertEqual(report["action"], "refused")
        self.assertTrue(any("digest mismatch" in p for p in report["problems"]), report["problems"])
        self.assertEqual(tree_digest(self.ws), before)
        self.assertEqual(report["state_digest"], first["state_digest"])
        installed = json.loads((orgpack.installed_dir(self.ws, fixture_org.PACK_ID) / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(installed["digest"], self.bundle["digest"])
        self.assertNotIn("tampered", (orgpack.installed_dir(self.ws, fixture_org.PACK_ID) / "items" / "checks" / "review-check.sh").read_text(encoding="utf-8"))

    def test_tampered_bundle_is_refused_on_an_empty_workspace_and_installs_nothing(self):
        bad = copy.deepcopy(self.bundle)
        bad["manifest"]["version"] = "1.0.9"
        bad_path = self.tmp / "tampered.json"
        bad_path.write_text(json.dumps(bad, indent=2), encoding="utf-8")
        empty = self.tmp / "empty-ws"
        report = orgpack.import_bundle(bad_path, empty, binary=self.binary)
        self.assertEqual(report["action"], "refused")
        self.assertFalse(orgpack.installed_dir(self.ws, fixture_org.PACK_ID).exists())
        self.assertFalse(orgpack.installed_dir(empty, fixture_org.PACK_ID).exists())

    def test_a_bad_declared_digest_is_refused(self):
        bad = copy.deepcopy(self.bundle)
        bad["digest"] = "0" * 64
        bad_path = self.tmp / "bad-digest.json"
        bad_path.write_text(json.dumps(bad, indent=2), encoding="utf-8")
        report = orgpack.import_bundle(bad_path, self.ws, binary=self.binary)
        self.assertEqual(report["action"], "refused")
        self.assertTrue(any("bundle digest mismatch" in p for p in report["problems"]))

    def test_unreadable_bundle_is_refused_not_crashed(self):
        bad_path = self.tmp / "not-json.json"
        bad_path.write_text("{not json", encoding="utf-8")
        report = orgpack.import_bundle(bad_path, self.ws, binary=self.binary)
        self.assertEqual(report["action"], "refused")
        self.assertFalse(report["ok"])

    def test_same_version_with_another_digest_refuses_to_overwrite(self):
        first = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        before = tree_digest(self.ws)
        other = copy.deepcopy(self.bundle)
        other["items"]["items/rules/release-second-review.json"] = other["items"]["items/rules/release-second-review.json"].replace('"version": 1', '"version": 2')
        row = next(r for r in other["manifest"]["included"] if r["asset"] == "rules/release-second-review.json")
        row["sha256"] = orgpack.sha256_bytes(other["items"]["items/rules/release-second-review.json"].encode("utf-8"))
        other["digest"] = orgpack.bundle_digest(other)
        other_path = self.tmp / "same-version-other-digest.json"
        other_path.write_text(json.dumps(other, indent=2), encoding="utf-8")
        report = orgpack.import_bundle(other_path, self.ws, binary=self.binary)
        self.assertEqual(report["action"], "refused")
        self.assertFalse(report["ok"])
        self.assertTrue(any("version conflict" in p for p in report["problems"]), report["problems"])
        self.assertEqual(tree_digest(self.ws), before)
        self.assertEqual(report["state_digest"], first["state_digest"])

    def test_older_version_refuses_to_downgrade(self):
        orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        before = tree_digest(self.ws)
        older = copy.deepcopy(self.bundle)
        older["manifest"]["version"] = "0.9.0"
        older["digest"] = orgpack.bundle_digest(older)
        older_path = self.tmp / "older.json"
        older_path.write_text(json.dumps(older, indent=2), encoding="utf-8")
        report = orgpack.import_bundle(older_path, self.ws, binary=self.binary)
        self.assertEqual(report["action"], "refused")
        self.assertTrue(any("downgrade" in p for p in report["problems"]), report["problems"])
        self.assertEqual(tree_digest(self.ws), before)

    def test_newer_version_upgrades_in_place_and_replays_its_cases(self):
        orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        newer = copy.deepcopy(self.bundle)
        newer["manifest"]["version"] = "1.1.0"
        suite = json.loads(newer["items"]["items/regression/cases.json"])
        suite["cases"].append({
            "id": "allow-extra-newer-case",
            "files": {
                "releases/1.9.1.md": "---\nrelease: 1.9.1\nauthor: gamma\n---\n# Notes\n",
                "reviews/1.9.1.md": "---\nrelease: 1.9.1\nreviewer: alpha\ndecision: approved\n---\n# Review\n",
            },
            "command": "sh scripts/review-check.sh 1.9.1",
            "expected_exit": 0,
        })
        text = json.dumps(suite, indent=2, sort_keys=True) + "\n"
        newer["items"]["items/regression/cases.json"] = text
        row = next(r for r in newer["manifest"]["included"] if r["asset"] == "regression/cases.json")
        row["sha256"] = orgpack.sha256_bytes(text.encode("utf-8"))
        newer["digest"] = orgpack.bundle_digest(newer)
        newer_path = self.tmp / "newer.json"
        newer_path.write_text(json.dumps(newer, indent=2), encoding="utf-8")
        report = orgpack.import_bundle(newer_path, self.ws, binary=self.binary)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["action"], "upgraded")
        self.assertEqual(report["installed_version"], "1.1.0")
        self.assertEqual(len(report["replayed"]), 13)
        self.assertTrue(report["replay_ok"])
        installed = json.loads((orgpack.installed_dir(self.ws, fixture_org.PACK_ID) / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(installed["version"], "1.1.0")
        self.assertEqual(installed["previous_version"], fixture_org.PACK_VERSION)
        # and re-importing the older 1.0.0 now refuses to downgrade
        back = orgpack.import_bundle(self.bundle_path, self.ws, binary=self.binary)
        self.assertEqual(back["action"], "refused")

    def test_a_broken_check_fails_its_case_and_surfaces_replay_ok_false(self):
        broken = copy.deepcopy(self.bundle)
        broken["items"]["items/checks/review-check.sh"] = "#!/bin/sh\nexit 0\n"
        row = next(r for r in broken["manifest"]["included"] if r["asset"] == "checks/review-check.sh")
        row["sha256"] = orgpack.sha256_bytes(broken["items"]["items/checks/review-check.sh"].encode("utf-8"))
        broken["digest"] = orgpack.bundle_digest(broken)
        path = self.tmp / "broken-check.json"
        path.write_text(json.dumps(broken, indent=2), encoding="utf-8")
        ws = self.tmp / "ws-broken"
        report = orgpack.import_bundle(path, ws, binary=self.binary)
        self.assertTrue(report["ok"], "import succeeds; the replay is what notices")
        self.assertFalse(report["replay_ok"])
        failed = [row["id"] for row in report["replayed"] if not row["passed"]]
        self.assertIn("block-no-review", failed)
        self.assertIn("allow-second-seat", [row["id"] for row in report["replayed"] if row["passed"]])


class StateTest(unittest.TestCase):
    def test_state_digest_is_stable_and_changes_with_content(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx1-state-"))
        try:
            ws = tmp / "ws"
            orgpack.installed_dir(ws, "p").mkdir(parents=True)
            (orgpack.installed_dir(ws, "p") / "a.txt").write_text("one\n", encoding="utf-8")
            first = tree_digest(ws)
            self.assertEqual(tree_digest(ws), first)
            (orgpack.installed_dir(ws, "p") / "a.txt").write_text("two\n", encoding="utf-8")
            self.assertNotEqual(tree_digest(ws), first)
            (orgpack.installed_dir(ws, "p") / "a.txt").write_text("one\n", encoding="utf-8")
            self.assertEqual(tree_digest(ws), first)
            (orgpack.installed_dir(ws, "p") / "b.txt").write_text("extra\n", encoding="utf-8")
            self.assertNotEqual(tree_digest(ws), first)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_version_key_orders_numeric_versions(self):
        self.assertLess(orgpack.version_key("0.9.0"), orgpack.version_key("1.0.0"))
        self.assertLess(orgpack.version_key("1.0.0"), orgpack.version_key("1.0.1"))
        self.assertLess(orgpack.version_key("1.0.9"), orgpack.version_key("1.0.10"))
        self.assertEqual(orgpack.version_key("1.0.0"), orgpack.version_key("1.0.0"))

    def test_a_slow_case_is_recorded_in_the_same_words(self):
        printed = "a line of the check " * 20 + "\n\nreplay allow — sh -c 'sh check.sh' (E-20261225-000001) PASS %s @nogit"
        cut = {orgpack.tail(printed % took).replace(took, "0.1s") for took in ("0.1s", "9.9s", "12.3s", "1800.0s")}
        self.assertEqual([len(text) for text in cut], [160], cut)


class SensitiveTest(unittest.TestCase):
    def test_listed_kinds_are_found_and_the_value_is_not_kept(self):
        cases = [
            ("call 13800000000 now", "cn-phone", "13800000000"),
            ("+8613800000000", "cn-phone", "13800000000"),
            ("id 11010519491231002X", "cn-id", "11010519491231002X"),
            ("-----BEGIN RSA PRIVATE KEY-----", "private-key", "BEGIN"),
            ("key AKIAIOSFODNN7EXAMPLE here", "aws-access-key", "AKIAIOSFODNN7EXAMPLE"),
            ("sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789", "api-key", "sk-ant"),
            ("sk_live_0123456789abcdefghij", "stripe-key", "sk_live"),
            ("ghp_0123456789abcdefghijklmnopqrstuvwx", "github-token", "ghp_"),
            ("xoxb-1234567890-abcdef", "slack-token", "xoxb-"),
            ("AIzaSyA1234567890abcdefghijklmnopqrstuv", "google-api-key", "AIza"),
            ("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnop", "jwt", "eyJhbGciOiJIUzI1NiJ9"),
            ("token Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe end", "high-entropy-token", "Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe"),
        ]
        for text, pattern, needle in cases:
            findings = sensitive.scan_text("field", text)
            self.assertTrue(any(f["pattern"] == pattern for f in findings), (text, findings))
            for finding in findings:
                self.assertNotIn(needle, json.dumps(finding), "the finding must not carry the value: %r" % finding)
                self.assertTrue(finding["id"].startswith("S-") and len(finding["id"]) == 14, finding)

    def test_ordinary_text_is_not_flagged(self):
        for text in [
            "echo retry-ok; echo done >&2",
            "d7f2c4626d8f0f8b1a2c3d4e5f6a7b8c9d0e1f2a",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "550e8400-e29b-41d4-a716-446655440000",
            "/" + "Users/someone/work/project/src/lib.rs",
            "docs/requirements/H2-evidence-retention.md",
            "harness.task.bundle/v1",
            "T-demo-20261221-add-retry",
            "retry with jitter added; next: ship it",
            "1380000000 short",
            "19900307 not an id",
            "the quick brown fox jumps over the lazy dog",
            "release: 1.1.1",
            "reviewer: beta",
        ]:
            self.assertEqual(sensitive.scan_text("x", text), [], text)

    def test_base64_is_decoded_before_reading_and_the_place_says_so(self):
        findings = sensitive.scan_text("echo", "echo MTM4MDAwMDAwMDA=")
        self.assertEqual([f["pattern"] for f in findings], ["cn-phone"], findings)
        self.assertTrue(findings[0]["place"].endswith(" line 1 (base64)"), findings[0]["place"])
        sentence = __import__("base64").b64encode(b"the quick brown fox jumps over the lazy dog").decode()
        self.assertEqual(sensitive.scan_text("x", sentence), [])
        key = __import__("base64").b64encode(b"sk-ant-0123456789abcdefghijklmnop").decode()
        patterns = [f["pattern"] for f in sensitive.scan_text("x", key)]
        self.assertIn("api-key", patterns)

    def test_scan_value_names_each_field_path_and_line(self):
        value = {
            "title": "call 13800000000",
            "dod": [{"check": "echo ok"}, {"check": "curl -H 'Authorization: Bearer Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQe'"}],
        }
        findings = sensitive.scan_value("task", value)
        self.assertEqual(sorted(f["place"] for f in findings), ["task.dod[1].check line 1", "task.title line 1"], findings)
        findings = sensitive.scan_text("handoff", "one\ntwo\nphone 13800000000\n")
        self.assertEqual(findings[0]["place"], "handoff line 3")

    def test_the_same_finding_has_the_same_id_and_a_moved_one_does_not(self):
        first = sensitive.scan_text("a", "phone 13800000000")
        again = sensitive.scan_text("a", "phone 13800000000")
        moved = sensitive.scan_text("b", "phone 13800000000")
        self.assertEqual(first[0]["id"], again[0]["id"])
        self.assertNotEqual(first[0]["id"], moved[0]["id"])


@unittest.skipUnless(HAS_BINARY, "no harness binary: the recorded pilot is checked by rust/tests/org_x1.rs")
class RecordedReportTest(unittest.TestCase):
    """The committed report from a real run must match what the code does today."""

    def setUp(self):
        self.report_path = ROOT / "results" / "report.json"
        if not self.report_path.is_file():
            self.skipTest("results/report.json not generated yet")

    def test_recorded_report_holds_every_invariant(self):
        doc = json.loads(self.report_path.read_text(encoding="utf-8"))
        self.assertEqual(doc["schema"], "harness.orgx1.report/v1")
        self.assertEqual(doc["org"]["done_exit"], 2, "the synthetic org task did not close (or closed trivially)")
        self.assertTrue(doc["org"]["raw_log_carries_token"])
        self.assertTrue(doc["org"]["inbox_carries_private_marker"])
        self.assertTrue(doc["org"]["request_approved"])
        exp = doc["export"]
        self.assertEqual(exp["counts"]["included"], 4)
        self.assertEqual(sorted(exp["included"]), [
            "acceptance/release-second-review.md", "checks/review-check.sh", "regression/cases.json", "rules/release-second-review.json",
        ])
        for cls in ("raw-logs", "customer-data", "credentials", "authorizations", "old-pass-verdicts"):
            self.assertIn(cls, exp["excluded_by_class"])
        self.assertTrue(all(row["class"] in exp["excluded_by_class"] for row in exp["excluded"]))
        self.assertTrue(all(row["path"] and row["class"] for row in exp["excluded"]))
        imp = doc["import"]
        self.assertEqual(imp["action"], "imported")
        self.assertTrue(imp["replay_ok"])
        self.assertEqual(len(imp["replayed"]), 12)
        self.assertTrue(all(r["passed"] for r in imp["replayed"]))
        self.assertTrue(all(r["runner"] == "harness-prove" and r["proved"] and r["evidence"].startswith("E-") for r in imp["replayed"]))
        idem = doc["idempotent"]
        self.assertEqual(idem["action"], "noop")
        self.assertTrue(idem["same_state"])
        self.assertEqual(idem["state_digest"], imp["state_digest"])
        self.assertEqual(len(doc["tamper"]), 4)
        for case in doc["tamper"]:
            self.assertEqual(case["action"], "refused", case)
            self.assertTrue(case["state_unchanged"], case)
            self.assertTrue(case["problems"], case)
        self.assertEqual(len(doc["conflicts"]), 2)
        for case in doc["conflicts"]:
            self.assertEqual(case["action"], "refused", case)
            self.assertTrue(case["state_unchanged"], case)
        up = doc["upgrade"]
        self.assertEqual(up["action"], "upgraded")
        self.assertTrue(up["replay_ok"])
        self.assertEqual(up["replayed"], 13)
        self.assertEqual(up["installed_version"], "1.1.0")
        leak = doc["leakage"]
        for key in ("customer-id", "customer-email", "publish-token", "private-marker", "old-verdict", "raw-log-line", "grant-note", "auth-record"):
            self.assertFalse(leak[key], "leaked %s" % key)
        self.assertTrue(leak["all_excluded"])
        self.assertEqual(len(leak["bundle-items"]), 4)
        self.assertTrue(doc["approval_refusal"]["excluded"])
        self.assertFalse(doc["approval_refusal"]["still_included"])
        self.assertTrue(doc["sensitive_refusal"]["refused"])
        self.assertFalse(doc["sensitive_refusal"]["value_echoed"])
        self.assertFalse(doc["sensitive_refusal"]["bundle_written"])
        raw = self.report_path.read_text(encoding="utf-8")
        for parts in (("", "Users", ""), ("", "private", "var", ""), ("", "tmp", ""), ("", "var", "folders", "")):
            forbidden = "/".join(parts)
            self.assertNotIn(forbidden, raw, "machine path in the recorded report")

    def test_fixture_approval_matches_the_fixture_pack(self):
        approval = json.loads((ROOT / "fixtures" / "approval.json").read_text(encoding="utf-8"))
        pack_dir = ROOT / "fixtures" / "pack"
        for rel in approval["approved"]:
            self.assertTrue((pack_dir / rel).is_file(), rel)
        for rel in approval["not_approved"]:
            self.assertTrue((pack_dir / rel).is_file(), rel)
            self.assertNotIn(rel, approval["approved"])


class PlatformIndependenceTest(unittest.TestCase):
    """The exported manifest must not depend on the machine that ran the pilot: pressure and reclaim
    files the binary writes only under high disk/load are pruned before the export."""

    def test_conditional_runtime_files_are_pruned_and_not_exported(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx1-platform-"))
        try:
            home, _ = fixture_org.make_org_home(tmp / "org-home")
            eng = home / "engineers" / "mira"
            (eng / "pressure.json").write_text('{"disk": true, "cpu": true}\n', encoding="utf-8")
            (eng / "pressure.json.lock").write_text("", encoding="utf-8")
            (eng / "reclaim.lock").write_text("", encoding="utf-8")
            before = orgpack.export_bundle(home, tmp / "with-pressure.json")
            paths = {row["path"]: row["class"] for row in before["manifest"]["excluded"]}
            self.assertEqual(paths.get("engineers/mira/pressure.json"), "runtime")
            self.assertEqual(paths.get("engineers/mira/pressure.json.lock"), "runtime")
            self.assertEqual(paths.get("engineers/mira/reclaim.lock"), "runtime")
            removed = orgpilot.prune_conditional_runtime(home)
            self.assertEqual(
                sorted(removed),
                ["engineers/mira/pressure.json", "engineers/mira/pressure.json.lock", "engineers/mira/reclaim.lock"],
            )
            after = orgpack.export_bundle(home, tmp / "without-pressure.json")
            self.assertNotIn("engineers/mira/pressure.json", {row["path"] for row in after["manifest"]["excluded"]})
            self.assertEqual(after["manifest"]["counts"]["excluded"], before["manifest"]["counts"]["excluded"] - 3)
            self.assertEqual(after["digest"], before["digest"], "pruning machine runtime state must not change the bundle")
            self.assertEqual(sorted(after["items"]), sorted(before["items"]))
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_prune_machine_slots_and_queue_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            resources = home / "resources-v1"
            (resources / "12").mkdir(parents=True)
            names = ["queue.json", "queue.json.lock", "pressure.json", "pressure.json.lock", "12/lock"]
            for name in names + ["12/keep", "lock"]:
                (resources / name).touch()
            removed = orgpilot.prune_conditional_runtime(home)
            self.assertCountEqual(removed, ["resources-v1/" + name for name in names])
            self.assertEqual(sorted(p.name for p in resources.rglob("*") if p.is_file()), ["keep", "lock"])

    def test_prune_leaves_other_files_alone(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx1-platform-"))
        try:
            home, _ = fixture_org.make_org_home(tmp / "org-home")
            (home / "pressure.json").write_text("{}", encoding="utf-8")  # not under an engineer home
            removed = orgpilot.prune_conditional_runtime(home)
            self.assertTrue((home / "pressure.json").is_file(), "only engineer-home pressure files are pruned")
            self.assertNotIn("pressure.json", removed)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


class CliTest(unittest.TestCase):
    def test_export_and_import_subcommands_round_trip(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx1-cli-"))
        try:
            home, _ = fixture_org.make_org_home(tmp / "org-home")
            out = tmp / "bundle.json"
            export = subprocess.run(
                [sys.executable, str(ROOT / "pack.py"), "export", "--org-home", str(home), "--out", str(out)],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
            )
            self.assertEqual(export.returncode, 0, export.stdout + export.stderr)
            info = json.loads(export.stdout)
            self.assertTrue(info["ok"])
            self.assertEqual(info["counts"]["included"], 4)
            ws = tmp / "workspace"
            binary = ["--binary", BINARY] if HAS_BINARY else []
            imported = subprocess.run(
                [sys.executable, str(ROOT / "pack.py"), "import", str(out), "--workspace", str(ws)] + binary,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
            )
            self.assertEqual(imported.returncode, 0, imported.stdout + imported.stderr)
            result = json.loads(imported.stdout)
            self.assertEqual(result["action"], "imported")
            self.assertTrue(result["replay_ok"])
            self.assertEqual(result["replayed"], 12)
            again = subprocess.run(
                [sys.executable, str(ROOT / "pack.py"), "import", str(out), "--workspace", str(ws)] + binary,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
            )
            again_result = json.loads(again.stdout)
            self.assertEqual(again_result["action"], "noop")
            self.assertEqual(again_result["state_digest"], result["state_digest"])
            state = subprocess.run(
                [sys.executable, str(ROOT / "pack.py"), "state", "--workspace", str(ws)],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
            )
            self.assertEqual(json.loads(state.stdout)["state_digest"], result["state_digest"])
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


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
    skipped = 0
    for case in flatten(side_by_side(loader)):
        if hasattr(case, "__unittest_skip__") and case.__unittest_skip__:
            # a skipped class: still count its methods as skipped
            for _ in range(case.countTestCases()):
                total += 1
                skipped += 1
                print("ok - %s (skipped)" % case.id().split(".")[-1])
            continue
        result = unittest.TestResult()
        case.run(result)
        total += 1
        if result.skipped:
            skipped += 1
            print("ok - %s (skipped)" % case.id().split(".")[-1])
        elif result.wasSuccessful():
            print("ok - %s" % case.id().split(".")[-1])
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (case.id().split(".")[-1], trace))
    print("orgx1 tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
