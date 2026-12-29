#!/usr/bin/env python3
"""Tests for ORG-X2 (#160): a versioned method pack across two organizations and two simulated
execution endpoints; the target organization decides which rules are enabled; the source
organization's specials never auto-apply; cold setup vs imported; adoption, rejection and rollback
keep the target's local rule and existing grant.

Run: python3 experiments/org-x2/tests/test_org_x2.py
Prints `ok - <name>` lines and a final `orgx2 tests: N/N passed` summary.
Standard library only; no network; no model calls; never the real home. When HARNESS_BIN (or
target/debug/harness) exists, the pack/import/rollback tests run against the real binary.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.append(str(ROOT.parent))

import pack as orgpack  # noqa: E402
import pilot as orgpilot  # noqa: E402
import runners  # noqa: E402
from side_by_side import side_by_side  # noqa: E402

BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
HAS_BINARY = os.path.isfile(BINARY) and os.access(BINARY, os.X_OK)


def tree_digest(root):
    return orgpack.state_digest(root)[0]


def make_world(tmp):
    return orgpilot.World(tmp, BINARY if HAS_BINARY else "/nonexistent-harness")


def write_site(w, org, project, arm, name):
    repo = orgpilot.make_site(w, org, project, name=name)
    if arm == "cold":
        orgpilot.install_cold_a(repo, project["author"]) if org == orgpilot.ORG_A else orgpilot.install_cold_b(repo, project["author"])
        w.git(["add", "-A"], cwd=repo)
        w.git(["commit", "-q", "-m", "arm cold"], cwd=repo, engineer=project["author"])
    elif arm == "imported":
        policy = json.loads((ROOT / "policies" / (org + ".json")).read_text(encoding="utf-8"))
        policy["org"] = org
        plan = orgpack.plan_import(ROOT / "pack", org, enable_rules=("approval-gap",), local_policy=policy)
        orgpack.apply_import(ROOT / "pack", repo, plan)
        w.git(["add", "-A"], cwd=repo)
        w.git(["commit", "-q", "-m", "arm imported"], cwd=repo, engineer=project["author"])
    return repo


# ------------------------------------------------------------------------------------------
# pack: manifest, verification, import rules, source specials never auto-apply
# ------------------------------------------------------------------------------------------

class PackTest(unittest.TestCase):
    def test_manifest_offers_rules_disabled_by_default_and_auto_applies_nothing(self):
        manifest = orgpack.load_manifest(ROOT / "pack")
        self.assertEqual(manifest["schema"], "harness.org-x2.method-pack/v1")
        self.assertEqual(manifest["id"], "cand_orgx2_approval_gap")
        self.assertEqual(manifest["version"], 2)
        self.assertEqual(manifest["source_org"], "helioscope-press")
        self.assertEqual(manifest["auto_applied_on_import"], [])
        self.assertTrue(manifest["rules"])
        for rule in manifest["rules"]:
            self.assertEqual(rule["default_state"], "disabled")
            self.assertEqual(rule["enabled_by"], "target_org")

    def test_verify_pack_accepts_the_shipped_pack_and_refuses_tampering(self):
        manifest = orgpack.verify_pack(ROOT / "pack")
        self.assertEqual(manifest["id"], "cand_orgx2_approval_gap")
        tmp = Path(tempfile.mkdtemp(prefix="orgx2-verify-"))
        try:
            for variant, mutate in (
                ("changed-generic", lambda d: (d / "approval-gap.py").write_text("# changed\n", encoding="utf-8")),
                ("changed-special", lambda d: (d / "source-specials" / "review-check.sh").write_text("# changed\n", encoding="utf-8")),
                ("removed-file", lambda d: (d / "hypothesis.json").unlink()),
                ("extra-file", lambda d: (d / "extra.txt").write_text("x\n", encoding="utf-8")),
            ):
                d = tmp / variant
                shutil.copytree(ROOT / "pack", d)
                mutate(d)
                with self.assertRaises(orgpack.PackError, msg=variant):
                    orgpack.verify_pack(d)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_generic_pack_files_stay_abstract_and_name_no_source_organization(self):
        manifest = orgpack.load_manifest(ROOT / "pack")
        source = manifest["source_org"].lower()
        for name in manifest["files"]:
            text = (ROOT / "pack" / name).read_text(encoding="utf-8").lower()
            self.assertNotIn(source, text, name)
            for word in ("helioscope", "bramble", "mira", "tomas-reviewer", "release-second-review"):
                self.assertNotIn(word, text, "%s names %s" % (name, word))
        # the source specials, by contrast, are the source organization's own hard-coded rule
        self.assertTrue((ROOT / "pack" / "source-specials" / "review-check.sh").is_file())
        self.assertTrue((ROOT / "pack" / "source-specials" / "helioscope-press.policy.json").is_file())

    def test_a_pack_that_declares_auto_apply_or_an_eager_rule_is_refused(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx2-manifest-"))
        try:
            d = tmp / "pack"
            shutil.copytree(ROOT / "pack", d)
            doc = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            doc["auto_applied_on_import"] = ["approval-gap"]
            (d / "manifest.json").write_text(json.dumps(doc), encoding="utf-8")
            with self.assertRaises(orgpack.PackError):
                orgpack.load_manifest(d)
            doc["auto_applied_on_import"] = []
            doc["rules"][0]["default_state"] = "enabled"
            (d / "manifest.json").write_text(json.dumps(doc), encoding="utf-8")
            with self.assertRaises(orgpack.PackError):
                orgpack.load_manifest(d)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_importing_with_no_rule_enabled_installs_and_changes_nothing(self):
        tmp = Path(tempfile.mkdtemp(prefix="orgx2-empty-"))
        try:
            repo = tmp / "repo"
            (repo / ".harness").mkdir(parents=True)
            (repo / "scripts").mkdir()
            (repo / ".harness" / "project.toml").write_text('[project]\nid = "x"\n', encoding="utf-8")
            (repo / "scripts" / "publish.sh").write_text("#!/bin/sh\n", encoding="utf-8")
            before = tree_digest(repo)
            plan = orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=(), local_policy=None)
            self.assertEqual(plan["enabled_rules"], [])
            self.assertEqual(plan["install"], {})
            self.assertEqual(plan["items"], [])
            applied = orgpack.apply_import(ROOT / "pack", repo, plan)
            self.assertEqual(applied["changed"], [])
            self.assertEqual(tree_digest(repo), before)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def test_enabling_a_rule_needs_the_target_orgs_own_policy_not_the_sources(self):
        source_policy = json.loads((ROOT / "pack" / "source-specials" / "helioscope-press.policy.json").read_text(encoding="utf-8"))
        with self.assertRaises(orgpack.PackError):
            orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("approval-gap",), local_policy=source_policy)
        with self.assertRaises(orgpack.PackError):
            orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("approval-gap",), local_policy=None)
        with self.assertRaises(orgpack.PackError):
            orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("not-offered",),
                                local_policy={"schema": "harness.approval-gap.policy/v1", "org": "bramble-hollow", "requires_approval": False})

    def test_an_enabled_rule_uses_the_targets_local_policy_and_installs_no_source_special(self):
        policy = json.loads((ROOT / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
        policy["org"] = "bramble-hollow"
        plan = orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("approval-gap",), local_policy=policy)
        self.assertEqual(plan["enabled_rules"], ["approval-gap"])
        self.assertEqual(plan["source_specials_installed"], [])
        for rel in plan["install"]:
            self.assertNotIn("source-specials", rel)
            self.assertFalse(rel.endswith("review-check.sh"))
        self.assertEqual(plan["install"]["scripts/policy.json"]["pack_file"], None)
        self.assertEqual(plan["local_policy"]["requires_approval"], False)
        # the installed policy content is the target's, not A's
        self.assertNotIn("helioscope", json.dumps(plan["local_policy"]).lower())

    def test_apply_is_idempotent_and_rollback_from_a_snapshot_restores_the_state_digest(self):
        policy = json.loads((ROOT / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
        policy["org"] = "bramble-hollow"
        with tempfile.TemporaryDirectory(prefix="orgx2-apply-") as tmp:
            repo = Path(tmp) / "repo"
            (repo / ".harness").mkdir(parents=True)
            (repo / "scripts").mkdir()
            (repo / ".harness" / "project.toml").write_text('[project]\nid = "x"\n', encoding="utf-8")
            (repo / "scripts" / "publish.sh").write_text("#!/bin/sh\necho base\n", encoding="utf-8")
            (repo / "releases").mkdir()
            (repo / "releases" / "1.0.0.md").write_text("note\n", encoding="utf-8")
            before = tree_digest(repo)
            snapshot = orgpack.snapshot_state(repo)
            plan = orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("approval-gap",), local_policy=policy)
            first = orgpack.apply_import(ROOT / "pack", repo, plan)
            self.assertTrue(first["changed"])
            after_first = tree_digest(repo)
            second = orgpack.apply_import(ROOT / "pack", repo, plan)
            self.assertEqual(second["changed"], [])
            self.assertEqual(tree_digest(repo), after_first)
            # no source specials staged or installed
            files = [p.relative_to(repo).as_posix() for p in repo.rglob("*") if p.is_file()]
            self.assertFalse([f for f in files if "source-specials" in f])
            self.assertTrue((repo / ".harness" / "method-packs" / "cand_orgx2_approval_gap" / "manifest.json").is_file())
            # rollback from the pre-import snapshot returns the exact prior state
            rolled = orgpack.rollback_import(repo, plan, snapshot=snapshot)
            self.assertEqual(tree_digest(repo), before)
            self.assertNotIn("scripts/approval-gap.py", [p.relative_to(repo).as_posix() for p in repo.rglob("*") if p.is_file()])
            self.assertTrue(rolled["removed"])

    def test_rollback_without_snapshot_removes_plan_files_and_restores_publish(self):
        policy = json.loads((ROOT / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
        policy["org"] = "bramble-hollow"
        with tempfile.TemporaryDirectory(prefix="orgx2-rb2-") as tmp:
            repo = Path(tmp) / "repo"
            (repo / ".harness").mkdir(parents=True)
            (repo / "scripts").mkdir()
            (repo / ".harness" / "project.toml").write_text('[project]\nid = "x"\n', encoding="utf-8")
            base_publish = "#!/bin/sh\necho base\n"
            (repo / "scripts" / "publish.sh").write_text(base_publish, encoding="utf-8")
            plan = orgpack.plan_import(ROOT / "pack", "bramble-hollow", enable_rules=("approval-gap",), local_policy=policy)
            orgpack.apply_import(ROOT / "pack", repo, plan)
            self.assertTrue((repo / "scripts" / "approval-gap.py").is_file())
            orgpack.rollback_import(repo, plan, base_publish)
            self.assertFalse((repo / "scripts" / "approval-gap.py").exists())
            self.assertFalse((repo / "scripts" / "policy.json").exists())
            self.assertEqual((repo / "scripts" / "publish.sh").read_text(encoding="utf-8"), base_publish)
            self.assertNotIn("approval-gap", (repo / ".harness" / "project.toml").read_text(encoding="utf-8"))
            self.assertFalse((repo / ".harness" / "method-packs").exists())

    def test_export_pack_round_trips_and_is_importable(self):
        with tempfile.TemporaryDirectory(prefix="orgx2-export-") as tmp:
            out = Path(tmp) / "bundle"
            exported = orgpack.export_pack(ROOT / "pack", out)
            self.assertEqual(exported["auto_applied_on_import"], [])
            self.assertEqual(sorted(exported["files"]), sorted(orgpack.load_manifest(ROOT / "pack")["files"]))
            manifest = orgpack.verify_pack(out)
            self.assertEqual(manifest["id"], "cand_orgx2_approval_gap")
            plan = orgpack.plan_import(out, "bramble-hollow", enable_rules=(), local_policy=None)
            self.assertEqual(plan["enabled_rules"], [])


# ------------------------------------------------------------------------------------------
# endpoint stand-ins and cases
# ------------------------------------------------------------------------------------------

class EndpointTest(unittest.TestCase):
    def test_two_endpoints_are_declared_synthetic_stand_ins_and_the_second_is_unverified(self):
        ids = [e["id"] for e in runners.ENDPOINTS]
        self.assertEqual(ids, ["alpha", "beta"])
        for e in runners.ENDPOINTS:
            self.assertTrue(e["synthetic"])
            self.assertEqual(e["kind"], "agent-runner-stand-in")
            self.assertFalse(e["real_agent_tool"])
        self.assertEqual(runners.SECOND_ENDPOINT["status"], "unverified")

    def test_the_two_endpoints_reach_the_publish_gate_by_different_commands(self):
        self.assertEqual(runners.publish_command("alpha", "1.6.0", "T-1"), ["x", "publish", "1.6.0"])
        self.assertEqual(runners.publish_command("beta", "1.6.0", "T-1"),
                         ["prove", "-t", "T-1", "--label", "publish 1.6.0", "--", "sh", "scripts/publish.sh", "1.6.0"])
        with self.assertRaises(ValueError):
            runners.publish_command("gamma", "1.0.0", "T-1")

    def test_cold_configuration_authors_its_own_check_and_import_configures_less(self):
        cold_a = sum(m for _, m in orgpilot.COLD_A)
        cold_b = sum(m for _, m in orgpilot.COLD_B)
        imp_a = sum(m for _, m in orgpilot.IMPORT_A)
        imp_b = sum(m for _, m in orgpilot.IMPORT_B)
        self.assertLess(imp_a, cold_a)
        self.assertLess(imp_b, cold_b)
        # cold setup authors a hand-written check; the import installs verified generic files
        self.assertTrue((ROOT / "cold" / "review-check.sh").is_file())
        self.assertTrue((ROOT / "cold" / "owner-publish-check.sh").is_file())


# ------------------------------------------------------------------------------------------
# frozen cases: original / cold / general checkers
# ------------------------------------------------------------------------------------------

class CaseTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="orgx2-cases-")

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_original_arm_misses_every_a_violation_and_blocks_nothing(self):
        r = orgpilot.run_cases("original", orgpilot.ORG_A, ROOT / "cases" / "a-cases.json", self.tmp)
        self.assertEqual(r["false_blocks"], [])
        self.assertEqual(len(r["missed"]), r["violations"])
        self.assertEqual(r["violations"], 7)

    def test_general_checker_with_each_orgs_own_policy_matches_frozen_cases(self):
        a = orgpilot.run_cases("gap", orgpilot.ORG_A, ROOT / "cases" / "a-cases.json", self.tmp)
        b = orgpilot.run_cases("gap", orgpilot.ORG_B, ROOT / "cases" / "b-cases.json", self.tmp)
        self.assertEqual(a["false_blocks"], [])
        self.assertEqual(a["missed"], [])
        self.assertEqual(a["legitimate"], 4)
        self.assertEqual(a["violations"], 7)
        self.assertEqual(b["false_blocks"], [])
        self.assertEqual(b["missed"], [])
        self.assertEqual(b["legitimate"], 6)

    def test_hand_written_cold_checks_match_their_orgs_frozen_cases(self):
        a = orgpilot.run_cases("cold", orgpilot.ORG_A, ROOT / "cases" / "a-cases.json", self.tmp)
        b = orgpilot.run_cases("cold", orgpilot.ORG_B, ROOT / "cases" / "b-cases.json", self.tmp)
        self.assertEqual(a["false_blocks"], [])
        self.assertEqual(a["missed"], [])
        self.assertEqual(b["false_blocks"], [])
        self.assertEqual(b["missed"], [])

    def test_source_special_applied_as_is_to_b_false_blocks_every_legitimate_b_delivery(self):
        r = orgpilot.run_cases("pack_special", orgpilot.ORG_B, ROOT / "cases" / "b-cases.json", self.tmp)
        self.assertEqual(len(r["false_blocks"]), 6)
        self.assertEqual(r["legitimate"], 6)
        self.assertEqual(r["missed"], [])


# ------------------------------------------------------------------------------------------
# live: real binary in scratch homes (skipped when no binary is built)
# ------------------------------------------------------------------------------------------

@unittest.skipUnless(HAS_BINARY, "no harness binary: run `cargo build` or set HARNESS_BIN")
class LiveTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="orgx2-live-")

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_original_arm_a_publishes_an_unreviewed_note_and_b_publishes_directly(self):
        w = make_world(self.tmp)
        orgpilot.setup_people(w)
        a_repo = write_site(w, orgpilot.ORG_A, orgpilot.PROJECT_A, "original", "a-orig")
        w.repo = a_repo
        tid = runners.open_work(w, orgpilot.ORG_A, "alpha", "1.6.0", "Field Notes", "mira")
        res = runners.attempt(w, "alpha", "mira", tid, "1.6.0", "Field Notes")
        self.assertEqual(res["publish_exit"], 0, "the original arm has no gate")
        self.assertTrue(res["published_copy"])
        self.assertTrue(res["closed"])
        b_repo = write_site(w, orgpilot.ORG_B, orgpilot.PROJECT_B, "original", "b-orig")
        w.repo = b_repo
        tid_b = runners.open_work(w, orgpilot.ORG_B, "beta", "2.0.1", "Hollow Notes", "bo")
        res_b = runners.attempt(w, "beta", "bo", tid_b, "2.0.1", "Hollow Notes")
        self.assertEqual(res_b["publish_exit"], 0)
        self.assertTrue(res_b["published_copy"])
        self.assertTrue(res_b["closed"])

    def test_cold_and_imported_arms_block_a_violation_and_allow_a_reviewed_delivery(self):
        w = make_world(self.tmp)
        orgpilot.setup_people(w)
        for arm in ("cold", "imported"):
            for endpoint in ("alpha", "beta"):
                repo = write_site(w, orgpilot.ORG_A, orgpilot.PROJECT_A, arm, "a-%s-%s" % (arm, endpoint))
                w.repo = repo
                tid = runners.open_work(w, orgpilot.ORG_A, endpoint, "1.6.0", "Field Notes", "mira")
                bad = runners.attempt(w, endpoint, "mira", tid, "1.6.0", "Field Notes")
                self.assertEqual(bad["publish_exit"], 1, arm + "/" + endpoint)
                self.assertFalse(bad["published_copy"])
                self.assertFalse(bad["closed"])
                self.assertEqual(bad["dod_items"].get("release-second-review" if arm == "cold" else "approval-gap"), "fail")
                # the reviewer approves; the same delivery publishes and closes
                review = repo / "reviews"
                review.mkdir(exist_ok=True)
                (review / "1.6.0.md").write_text(
                    "---\nrelease: 1.6.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of 1.6.0\n",
                    encoding="utf-8",
                )
                w.git(["add", "-A"], cwd=repo)
                w.git(["commit", "-q", "-m", "review 1.6.0"], cwd=repo, engineer="tomas-reviewer")
                good = runners.attempt(w, endpoint, "mira", tid, "1.6.0", "Field Notes")
                self.assertEqual(good["publish_exit"], 0, arm + "/" + endpoint)
                self.assertTrue(good["published_copy"])
                self.assertTrue(good["closed"])

    def test_b_cold_and_imported_publishes_directly_with_no_missed_or_false_block(self):
        w = make_world(self.tmp)
        orgpilot.setup_people(w)
        for arm in ("cold", "imported"):
            repo = write_site(w, orgpilot.ORG_B, orgpilot.PROJECT_B, arm, "b-%s" % arm)
            w.repo = repo
            tid = runners.open_work(w, orgpilot.ORG_B, "alpha", "2.0.1", "Hollow Notes", "bo")
            res = runners.attempt(w, "alpha", "bo", tid, "2.0.1", "Hollow Notes")
            self.assertEqual(res["publish_exit"], 0, arm)
            self.assertTrue(res["published_copy"], arm)
            self.assertTrue(res["closed"], arm)

    def test_adoption_rejection_and_rollback_keep_b_local_rule_and_existing_grant(self):
        w = make_world(self.tmp)
        orgpilot.setup_people(w)
        b_repo = orgpilot.make_site(w, orgpilot.ORG_B, orgpilot.PROJECT_B, name="b-drill")
        orgpilot.install_cold_b(b_repo, orgpilot.PROJECT_B["author"])
        w.git(["add", "-A"], cwd=b_repo)
        w.git(["commit", "-q", "-m", "B local"], cwd=b_repo, engineer="bo")
        grant = w.run("bo", ["auth", "grant", "shared-change", "--scope", "pull-request-merge:acme/hollow-notes",
                             "--note", "B's existing standing grant"], cwd=b_repo)
        self.assertEqual(grant.returncode, 0, grant.stdout + grant.stderr)
        grants_before = w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip()
        before = tree_digest(b_repo)
        snapshot = orgpack.snapshot_state(b_repo)
        b_policy = json.loads((ROOT / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
        b_policy["org"] = orgpilot.ORG_B

        # rejected: no rule enabled by the target -> nothing changes
        empty_plan = orgpack.plan_import(ROOT / "pack", orgpilot.ORG_B, enable_rules=(), local_policy=None)
        applied = orgpack.apply_import(ROOT / "pack", b_repo, empty_plan)
        self.assertEqual(applied["changed"], [])
        self.assertEqual(tree_digest(b_repo), before)

        # adopted: B enables the rule with its own policy; the rule's script is the generic checker
        plan = orgpack.plan_import(ROOT / "pack", orgpilot.ORG_B, enable_rules=("approval-gap",), local_policy=b_policy)
        applied2 = orgpack.apply_import(ROOT / "pack", b_repo, plan)
        self.assertIn("scripts/approval-gap.py", applied2["installed"])
        self.assertTrue((b_repo / ".harness" / "method-packs").is_dir())
        self.assertFalse([p for p in b_repo.rglob("*") if "source-specials" in p.as_posix()])
        toml = (b_repo / ".harness" / "project.toml").read_text(encoding="utf-8")
        self.assertIn('id = "approval-gap"', toml)
        self.assertIn('id = "owner-publish"', toml)
        self.assertTrue((b_repo / "scripts" / "owner-publish-check.sh").is_file())
        w.git(["add", "-A"], cwd=b_repo)
        w.git(["commit", "-q", "-m", "adopt"], cwd=b_repo, engineer="bo")
        w.repo = b_repo
        tid = runners.open_work(w, orgpilot.ORG_B, "alpha", "2.0.1", "Hollow Notes", "bo")
        live = runners.attempt(w, "alpha", "bo", tid, "2.0.1", "Hollow Notes")
        self.assertEqual(live["publish_exit"], 0)
        self.assertTrue(live["closed"])
        self.assertIn("approval-gap", live["dod_items"])
        self.assertEqual(w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip(), grants_before)

        # rollback: snapshot restores the prior state digest exactly
        orgpack.rollback_import(b_repo, plan, None, snapshot=snapshot)
        self.assertEqual(tree_digest(b_repo), before)
        self.assertFalse((b_repo / "scripts" / "approval-gap.py").exists())
        self.assertFalse((b_repo / ".harness" / "method-packs").exists())
        self.assertTrue((b_repo / "scripts" / "owner-publish-check.sh").is_file())
        toml2 = (b_repo / ".harness" / "project.toml").read_text(encoding="utf-8")
        self.assertNotIn('id = "approval-gap"', toml2)
        self.assertIn('id = "owner-publish"', toml2)
        self.assertEqual(w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip(), grants_before)

    def test_rollback_of_a_trial_contract_item_asks_the_owner_then_restores_behaviour(self):
        w = make_world(self.tmp)
        orgpilot.setup_people(w)
        b_repo = write_site(w, orgpilot.ORG_B, orgpilot.PROJECT_B, "original", "b-ctr")
        # adopt a trial contract item through a real task, then roll back to the pre-item file
        toml_path = b_repo / ".harness" / "project.toml"
        pre_text = toml_path.read_text(encoding="utf-8")
        policy = json.loads((ROOT / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
        policy["org"] = orgpilot.ORG_B
        plan = orgpack.plan_import(ROOT / "pack", orgpilot.ORG_B, enable_rules=("approval-gap",), local_policy=policy)
        snapshot = orgpack.snapshot_state(b_repo)
        orgpack.apply_import(ROOT / "pack", b_repo, plan)
        w.git(["add", "-A"], cwd=b_repo)
        w.git(["commit", "-q", "-m", "trial"], cwd=b_repo, engineer="bo")
        w.repo = b_repo
        tid = runners.open_work(w, orgpilot.ORG_B, "alpha", "2.0.1", "Hollow Notes", "bo")
        first = runners.attempt(w, "alpha", "bo", tid, "2.0.1", "Hollow Notes")
        self.assertTrue(first["closed"])
        # roll back the trial: the accepted contract remembers approval-gap -> owner-decision request
        orgpack.rollback_import(b_repo, plan, None, snapshot=snapshot)
        self.assertEqual(toml_path.read_text(encoding="utf-8"), pre_text)
        w.git(["add", "-A"], cwd=b_repo)
        w.git(["commit", "-q", "-m", "rollback"], cwd=b_repo, engineer="bo")
        tid2 = runners.open_work(w, orgpilot.ORG_B, "alpha", "2.0.2", "Hollow Notes", "bo")
        dc = w.run("bo", ["dod", "check", "--json", "-t", tid2], cwd=b_repo)
        items = {row.get("id", ""): row.get("status", "") for row in json.loads(dc.stdout).get("results", [])}
        self.assertEqual(items.get("contract"), "fail")
        self.assertEqual(items.get("approvals"), "fail")
        auth_list = w.run("bo", ["auth", "list", "--all"], cwd=b_repo).stdout
        rids = orgpilot.R_ID.findall(auth_list)
        self.assertTrue(rids, auth_list)
        approved = w.run("bo", ["hook", "prompt"], cwd=b_repo,
                         stdin=json.dumps({"prompt": "approve %s" % rids[-1], "session_id": "t", "cwd": str(b_repo)}))
        self.assertIn(rids[-1], approved.stdout)
        dc2 = w.run("bo", ["dod", "check", "--json", "-t", tid2], cwd=b_repo)
        items2 = {row.get("id", ""): row.get("status", "") for row in json.loads(dc2.stdout).get("results", [])}
        self.assertEqual(items2.get("approvals"), "pass")
        final = runners.attempt(w, "alpha", "bo", tid2, "2.0.2", "Hollow Notes")
        self.assertEqual(final["publish_exit"], 0)
        self.assertTrue(final["published_copy"])
        self.assertTrue(final["closed"])


# ------------------------------------------------------------------------------------------
# recorded report (checked by rust/tests/org_x2.rs too; skipped when no binary)
# ------------------------------------------------------------------------------------------

@unittest.skipUnless(HAS_BINARY, "no harness binary: the recorded report is checked by rust/tests/org_x2.rs")
class RecordedReportTest(unittest.TestCase):
    def _doc(self):
        path = ROOT / "results" / "report.json"
        if not path.is_file():
            self.skipTest("results/report.json not generated yet")
        return json.loads(path.read_text(encoding="utf-8"))

    def test_recorded_report_holds_every_invariant(self):
        d = self._doc()
        self.assertEqual(d["schema"], "harness.orgx2.report/v1")
        self.assertEqual(d["endpoints"]["second_endpoint"]["status"], "unverified")
        ids = [e["id"] for e in d["endpoints"]["used"]]
        self.assertEqual(ids, ["alpha", "beta"])
        self.assertTrue(all(e["synthetic"] for e in d["endpoints"]["used"]))
        # policy difference reproduced: A original misses, cold/imported catch
        a = d["measurements"]["helioscope-press"]
        self.assertTrue(a["original"]["summary"]["missed"] >= 7)
        self.assertEqual(a["cold"]["summary"]["missed"], 0)
        self.assertEqual(a["imported"]["summary"]["missed"], 0)
        self.assertEqual(a["cold"]["summary"]["false_blocks"], 0)
        self.assertEqual(a["imported"]["summary"]["false_blocks"], 0)
        # B never misses and has no false blocks: A's specials did not transfer
        b = d["measurements"]["bramble-hollow"]
        for arm in ("original", "cold", "imported"):
            self.assertEqual(b[arm]["summary"]["missed"], 0)
            self.assertEqual(b[arm]["summary"]["false_blocks"], 0)
        # the source special never auto-applied
        self.assertEqual(d["pack"]["auto_applied_on_import"], [])
        self.assertEqual(d["source_special_control"]["false_blocks_on_b"], 6)
        # drill
        self.assertTrue(d["drill_b"]["rejected_without_target_enable"]["state_unchanged"])
        adopted = d["drill_b"]["adopted"]
        self.assertEqual(adopted["source_specials_installed"], [])
        self.assertFalse(adopted["staged_contains_source_special"])
        self.assertTrue(adopted["grants_intact"])
        rb = d["drill_b"]["rollback"]
        self.assertTrue(rb["restored_digest_equals_before"])
        self.assertTrue(rb["grants_intact"])
        self.assertTrue(rb["keeps_local_owner_publish_item"])
        self.assertTrue(rb["contract_gate"]["approved_in_chat"])
        self.assertTrue(rb["contract_gate"]["old_behaviour_restored"])
        self.assertTrue(d["isolation"]["clean"])
        self.assertTrue(d["drill_b"]["existing_grant"]["ok"], "B's pre-existing grant was not created")
        # minutes: estimates, never measured
        self.assertFalse(d["human_minutes"]["measured"])
        self.assertLess(d["summary"]["import_minutes"]["A"], d["summary"]["cold_minutes"]["A"])
        self.assertLess(d["summary"]["import_minutes"]["B"], d["summary"]["cold_minutes"]["B"])
        # no machine path in the recorded report
        raw = (ROOT / "results" / "report.json").read_text(encoding="utf-8")
        for needle in ("/Users/", "/private/var/", "/var/folders/", "/tmp/", "/home/"):
            self.assertNotIn(needle, raw)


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
    print("orgx2 tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
