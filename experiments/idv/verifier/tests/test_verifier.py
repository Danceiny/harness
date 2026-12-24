#!/usr/bin/env python3
"""IDV verifier-side tests (V01–V05, issues #123–#127).

Run: python3 -B verifier/tests/test_verifier.py
Prints `ok - <name>` lines and a final `idv verifier tests: N/N passed` summary.
Standard library only; offline; never the real home.

Public regression lives in ../test_pilot.py and is reported separately: public samples
never count as blind.
"""
from __future__ import annotations

from copy import deepcopy
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from contextlib import redirect_stdout

VERIFIER_DIR = Path(__file__).resolve().parent.parent
IDV_DIR = VERIFIER_DIR.parent
sys.path.insert(0, str(IDV_DIR))
sys.path.insert(0, str(VERIFIER_DIR))

import fixture  # noqa: E402
import pilot  # noqa: E402
from pilot import CONTRACT, ORDER, build_manifest, digest, evaluate, recheck_only  # noqa: E402
from verifier import blind, freeze, probe, report  # noqa: E402

R = fixture.revisions()
WEB, WEB_USD = R["web"], R["web_usd"]
API, API_OLD, API_120 = R["api"], R["api_old"], R["api_120"]
TARGETS = {"web": WEB, "api": API}
MANIFEST = build_manifest("quote-1", "local", TARGETS, 1000)
PINS = (digest(CONTRACT), digest(MANIFEST))


def claim_for(runtime, at=1000, env="local", actor="verifier", schema="idv.claim/v2"):
    obs = probe.probe_synthetic(runtime, at, env, actor)
    claim = {"schema": schema, "task": "quote-1", "environment": "local",
             "builder": "builder", "targets": dict(TARGETS), "observations": obs}
    if schema == "idv.claim/v2":
        claim["manifest"] = deepcopy(MANIFEST)
    return claim


def failing(report_doc):
    return [k for k in ORDER
            if report_doc.get("checks", {}).get(k, {}).get("result") == "fail"]


class Freeze(unittest.TestCase):
    """V01 (#123): frozen contract, verifier sign-off, executor cannot override."""

    def test_frozen_contract_is_current_and_valid(self):
        ok, message = freeze.check()
        self.assertTrue(ok, message)
        self.assertIn("idv-freeze-ok", message)
        record = json.loads((VERIFIER_DIR / "frozen-contract.json").read_text())
        self.assertEqual(record["contract_version"], "v1")
        self.assertEqual(record["signer_role"], "independent verifier")
        self.assertEqual(record["frozen_at"], "2026-12-23T12:00:00Z")
        self.assertEqual(record["pin"], digest(CONTRACT))
        self.assertEqual(record["contract"]["version"], "v1")
        self.assertEqual(record["pins"]["expected_quote"], 200)
        self.assertEqual(record["pins"]["severity"],
                         {"web": "critical", "api": "critical", "quote": "critical"})
        self.assertEqual(record["pins"]["sources"],
                         {"web": "runtime", "api": "runtime", "quote": "browser"})
        self.assertEqual(record["pins"]["max_age_seconds"], 300)
        self.assertEqual(record["pins"]["offline_budget"],
                         {"model_calls": 0, "external_calls": 0, "rounds": 2})

    def test_modified_contract_is_rejected_with_binding(self):
        changed = deepcopy(CONTRACT)
        changed["required"]["quote"]["expected"] = 250
        # The verifier always pins the digest of the frozen contract (from the frozen
        # record). An executor that presents a modified contract no longer matches it,
        # whatever digest the executor claims for itself.
        frozen = json.loads((VERIFIER_DIR / "frozen-contract.json").read_text())
        frozen_pins = (frozen["pin"], digest(MANIFEST))
        got = evaluate(claim_for(TARGETS), changed, frozen_pins, 1000, manifest=MANIFEST)
        self.assertEqual(got["result"], "insufficient")
        self.assertEqual(got["reason"], "binding")
        self.assertEqual(got["recheck"], list(ORDER))
        # A modified manifest pin is refused the same way.
        changed_manifest = deepcopy(MANIFEST)
        changed_manifest["targets"]["api"] = API_120
        got = evaluate(claim_for(TARGETS), CONTRACT,
                       (frozen["pin"], digest(changed_manifest)), 1000,
                       manifest=changed_manifest)
        self.assertEqual(got["result"], "insufficient")
        self.assertEqual(got["reason"], "binding")

    def test_modified_frozen_record_fails_check(self):
        with tempfile.TemporaryDirectory(prefix="idv-freeze-") as tmp:
            tmp = Path(tmp)
            frozen = tmp / "frozen-contract.json"
            shutil.copyfile(VERIFIER_DIR / "frozen-contract.json", frozen)
            ok, message = freeze.check(IDV_DIR / "contract.json", frozen)
            self.assertTrue(ok, message)
            record = json.loads(frozen.read_text())
            record["pin"] = "0" * 64
            frozen.write_text(json.dumps(record))
            ok, message = freeze.check(IDV_DIR / "contract.json", frozen)
            self.assertFalse(ok)
            self.assertIn("modified", message)
            # A changed contract on disk no longer matches the frozen pin either.
            shutil.copyfile(VERIFIER_DIR / "frozen-contract.json", frozen)
            contract = tmp / "contract.json"
            changed = deepcopy(CONTRACT)
            changed["max_age_seconds"] = 900
            contract.write_text(json.dumps(changed))
            ok, message = freeze.check(contract, frozen)
            self.assertFalse(ok)
            self.assertIn("does not match the frozen pin", message)

    def test_check_cli_fails_on_changed_contract(self):
        with tempfile.TemporaryDirectory(prefix="idv-freeze-cli-") as tmp:
            tmp = Path(tmp)
            contract = tmp / "contract.json"
            changed = deepcopy(CONTRACT)
            changed["required"]["quote"]["expected"] = 201
            contract.write_text(json.dumps(changed))
            proc = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "freeze.py"), "check",
                 "--contract", str(contract),
                 "--frozen", str(VERIFIER_DIR / "frozen-contract.json")],
                capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0, proc.stdout)
            self.assertIn("does not match the frozen pin", proc.stdout)

    def test_freeze_refuses_overwrite_and_amend_keeps_old_version(self):
        with tempfile.TemporaryDirectory(prefix="idv-freeze-amend-") as tmp:
            tmp = Path(tmp)
            contract = tmp / "contract.json"
            frozen = tmp / "frozen-contract.json"
            shutil.copyfile(IDV_DIR / "contract.json", contract)
            proc = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "freeze.py"), "freeze",
                 "--contract", str(contract), "--out", str(frozen),
                 "--reason", "test freeze", "--version", "v1"],
                capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            original = frozen.read_text()
            # Second freeze refuses to overwrite.
            again = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "freeze.py"), "freeze",
                 "--contract", str(contract), "--out", str(frozen), "--reason", "again"],
                capture_output=True, text=True)
            self.assertNotEqual(again.returncode, 0)
            self.assertEqual(frozen.read_text(), original)
            # Amend needs a new version; the old record is kept beside the new one.
            v2 = deepcopy(CONTRACT)
            v2["version"] = "v2"
            v2["required"]["web"]["note"] = "amended"
            contract.write_text(json.dumps(v2))
            amend = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "freeze.py"), "freeze", "--amend",
                 "--contract", str(contract), "--out", str(frozen),
                 "--reason", "tighten web note", "--version", "v2"],
                capture_output=True, text=True)
            self.assertEqual(amend.returncode, 0, amend.stderr)
            self.assertTrue((tmp / "frozen-contract.v1.json").is_file())
            self.assertEqual(json.loads((tmp / "frozen-contract.v1.json").read_text())["pin"],
                             digest(CONTRACT))
            new = json.loads(frozen.read_text())
            self.assertEqual(new["contract_version"], "v2")
            self.assertEqual(new["supersedes"]["version"], "v1")
            self.assertEqual(new["reason"], "tighten web note")
            ok, message = freeze.check(contract, frozen)
            self.assertTrue(ok, message)
            # Amending v1 to the same version is refused.
            same = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "freeze.py"), "freeze", "--amend",
                 "--contract", str(contract), "--out", str(frozen), "--reason", "x",
                 "--version", "v2"],
                capture_output=True, text=True)
            self.assertNotEqual(same.returncode, 0)


class Isolation(unittest.TestCase):
    """V02 (#124): holdout answers never enter the executor side; probe is read-only."""

    def test_holdout_composition_and_key(self):
        cases = json.loads((VERIFIER_DIR / "holdout" / "cases.json").read_text())["cases"]
        key = json.loads((VERIFIER_DIR / "holdout" / "answer-key.json").read_text())["cases"]
        self.assertEqual(len(cases), 12)
        self.assertEqual(len(key), 12)
        kinds = [row["kind"] for row in key]
        self.assertEqual(kinds.count("valid"), 3)
        self.assertEqual(kinds.count("error"), 3)
        self.assertEqual(kinds.count("insufficient"), 6)
        errors = [row["id"] for row in key if row["kind"] == "error"]
        self.assertIn("H04-wrong-api-revision", errors)
        self.assertIn("H05-wrong-quote-value", errors)
        self.assertIn("H06-incompatible-pair", errors)
        self.assertEqual({row["id"] for row in cases}, {row["id"] for row in key})

    def test_executor_evaluates_without_verifier_directory(self):
        cases = json.loads((VERIFIER_DIR / "holdout" / "cases.json").read_text())["cases"]
        key = {row["id"]: row for row in json.loads(
            (VERIFIER_DIR / "holdout" / "answer-key.json").read_text())["cases"]}
        with tempfile.TemporaryDirectory(prefix="idv-isolation-") as tmp:
            sandbox = blind.make_sandbox(tmp)
            names = sorted(p.name for p in sandbox.iterdir())
            self.assertNotIn("verifier", names)
            self.assertEqual([n for n in names if n.endswith(".json")], ["contract.json"])
            self.assertEqual(sorted(n for n in names if n.endswith(".py")),
                             ["executor_run.py", "fixture.py", "pilot.py"])
            jobs = []
            for case in cases:
                jobs.append({"id": case["id"], "claim": case["claim"],
                             "contract": case.get("contract_override", CONTRACT),
                             "pins": [digest(CONTRACT), digest(case["manifest"])],
                             "now": case["now"], "manifest": case["manifest"]})
            out = blind.run_executor(sandbox, {"jobs": jobs})
            for job, report_doc in zip(jobs, out["reports"]):
                got = blind.pick(report_doc)
                self.assertTrue(blind.matches(key[job["id"]]["expected"], got),
                                "%s: %r != %r" % (job["id"], got, key[job["id"]]["expected"]))

    def test_executor_without_verifier_matches_in_process(self):
        # Same claim, same report: in process (full checkout) and in an executor-only copy.
        case = json.loads((VERIFIER_DIR / "holdout" / "cases.json").read_text())["cases"][3]
        in_process = evaluate(case["claim"], case.get("contract_override", CONTRACT),
                              (digest(CONTRACT), digest(case["manifest"])), case["now"],
                              manifest=case["manifest"])
        with tempfile.TemporaryDirectory(prefix="idv-copy-") as tmp:
            sandbox = blind.make_sandbox(tmp)
            # Hiding verifier/ in the copied tree proves nothing under it is read.
            self.assertFalse((sandbox / "verifier").exists())
            payload = {"jobs": [{"claim": case["claim"],
                                 "contract": case.get("contract_override", CONTRACT),
                                 "pins": [digest(CONTRACT), digest(case["manifest"])],
                                 "now": case["now"], "manifest": case["manifest"]}]}
            out = blind.run_executor(sandbox, payload)
        self.assertEqual(out["reports"][0], in_process)

    def test_probe_reads_runtime_and_quote_without_writing(self):
        obs = probe.probe_synthetic({"web": WEB, "api": API_OLD}, 1000)
        self.assertEqual([row["id"] for row in obs], ["web", "api", "quote"])
        self.assertEqual(obs[0]["value"], WEB)
        self.assertEqual(obs[1]["value"], API_OLD)
        self.assertEqual(obs[2]["value"], 200)  # 2 guests x 100 CNY from the old API
        self.assertEqual(obs[2]["source"], "browser")
        self.assertEqual(obs[2]["versions"], {"web": WEB, "api": API_OLD})
        obs = probe.probe_synthetic({"web": WEB, "api": API_120}, 1000)
        self.assertEqual(obs[2]["value"], 240)
        # Probe is read-only: it writes nothing into the IDV directory or a scratch root.
        before = {p.name: p.stat().st_mtime_ns for p in IDV_DIR.iterdir()}
        probe.probe_synthetic({"web": WEB, "api": API}, 1000)
        after = {p.name: p.stat().st_mtime_ns for p in IDV_DIR.iterdir()}
        self.assertEqual(before, after)

    def test_probe_git_reads_two_repos_without_writing(self):
        # Git-backed probe: two real temporary repos and a runtime map; read-only.
        with tempfile.TemporaryDirectory(prefix="idv-probe-git-") as tmp:
            root = Path(tmp)
            env = dict(PATH=os.environ["PATH"], HOME=tmp, HARNESS_HOME=tmp,
                       GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                       GIT_AUTHOR_NAME="Fixture", GIT_COMMITTER_NAME="Fixture",
                       GIT_AUTHOR_EMAIL="fixture@example.invalid",
                       GIT_COMMITTER_EMAIL="fixture@example.invalid",
                       GIT_AUTHOR_DATE="2000-01-01T00:00:00Z",
                       GIT_COMMITTER_DATE="2000-01-01T00:00:00Z")
            shas = {}
            for repo, payload in (("web", {"guests": 2}),
                                  ("api", {"rate": 100, "currency": "CNY"}),
                                  ("api", {"rate": 100})):
                repo_dir = root / repo
                if not repo_dir.exists():
                    repo_dir.mkdir()
                    subprocess.check_call(["git", "init", "-q"], cwd=repo_dir, env=env)
                (repo_dir / "data.json").write_text(json.dumps(payload))
                subprocess.check_call(["git", "add", "data.json"], cwd=repo_dir, env=env)
                subprocess.check_call(["git", "commit", "-qm", "x"], cwd=repo_dir, env=env)
                sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo_dir,
                                              env=env, text=True).strip()
                if repo == "api" and len(payload) == 1:
                    shas["api_old"] = sha
                else:
                    shas[repo] = sha
            runtime = {"web": shas["web"], "api": shas["api_old"]}
            (root / "runtime.json").write_text(json.dumps(runtime))
            before = {p2.name: p2.stat().st_mtime_ns for p2 in root.iterdir()}
            rows = probe.probe_git(root, 1000)
            after = {p2.name: p2.stat().st_mtime_ns for p2 in root.iterdir()}
            self.assertEqual(before, after)
            self.assertEqual(rows[0]["value"], shas["web"])
            self.assertEqual(rows[1]["value"], shas["api_old"])
            self.assertEqual(rows[2]["value"], 200)
            self.assertEqual(rows[2]["versions"], runtime)


class Binding(unittest.TestCase):
    """V03 (#125): manifest, claim, observation linkage and digest change detection."""

    def test_manifest_is_separate_from_observations(self):
        claim = claim_for({"web": WEB, "api": API_OLD})
        self.assertEqual(claim["manifest"]["targets"], TARGETS)
        self.assertNotEqual(claim["observations"][1]["value"], TARGETS["api"])
        self.assertEqual(claim["manifest"]["schema"], "idv.manifest/v1")
        self.assertEqual(claim["manifest"]["pinned_at"], 1000)
        self.assertEqual(claim["schema"], "idv.claim/v2")

    def test_every_digest_change_is_detected(self):
        claim = claim_for(TARGETS)
        self.assertEqual(evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)["result"], "pass")
        # Change a target SHA in the manifest: the pin no longer matches.
        changed_manifest = deepcopy(MANIFEST)
        changed_manifest["targets"]["api"] = API_120
        got = evaluate(claim, CONTRACT, (digest(CONTRACT), digest(changed_manifest)), 1000,
                       manifest=changed_manifest)
        self.assertEqual(got["result"], "insufficient")
        self.assertEqual(got["reason"], "binding")
        # Change an unrelated manifest field (pinned_at): digest changes.
        changed_manifest = deepcopy(MANIFEST)
        changed_manifest["pinned_at"] = 1001
        got = evaluate(claim, CONTRACT, PINS, 1000, manifest=changed_manifest)
        self.assertEqual(got["result"], "insufficient")
        # Claim targets differ from the pinned manifest.
        tampered = deepcopy(claim)
        tampered["targets"]["api"] = API_120
        self.assertEqual(evaluate(tampered, CONTRACT, PINS, 1000, manifest=MANIFEST)["result"],
                         "insufficient")
        # Change an observation: the report's observation digest changes.
        changed_obs = deepcopy(claim)
        changed_obs["observations"][1]["evidence"] = "P22"
        first = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
        second = evaluate(changed_obs, CONTRACT, PINS, 1000, manifest=MANIFEST)
        self.assertNotEqual(first["observations"], second["observations"])
        # Change the contract: the frozen pin no longer matches it.
        changed_contract = deepcopy(CONTRACT)
        changed_contract["max_age_seconds"] = 600
        got = evaluate(claim, changed_contract, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got["result"], "insufficient")
        self.assertEqual(got["reason"], "binding")

    def test_claim_manifest_must_match_for_v2(self):
        claim = claim_for(TARGETS)
        del claim["manifest"]
        # A v2 claim without its manifest and no verifier-pinned manifest is insufficient.
        self.assertEqual(evaluate(claim, CONTRACT, PINS, 1000)["result"], "insufficient")
        # With the verifier's own pinned manifest the claim is still evaluated.
        self.assertEqual(evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)["result"],
                         "pass")
        # Legacy idv.claim/v1 still works with digest(targets) as the second pin.
        legacy = fixture.sample(True)
        legacy_pins = (digest(CONTRACT), digest(legacy["targets"]))
        self.assertEqual(evaluate(legacy, CONTRACT, legacy_pins, 1000)["result"], "pass")
        # v2 is bound to the manifest digest, never to digest(targets).
        self.assertEqual(evaluate(claim_for(TARGETS), CONTRACT,
                                  (digest(CONTRACT), digest(TARGETS)), 1000, manifest=MANIFEST)["result"],
                         "insufficient")

    def test_missing_evidence_never_passes(self):
        for drop in ORDER:
            claim = claim_for(TARGETS)
            claim["observations"] = [o for o in claim["observations"] if o["id"] != drop]
            got = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
            self.assertEqual(got["result"], "insufficient", drop)
            self.assertNotEqual(got["checks"][drop]["result"], "pass")
        claim = claim_for(TARGETS)
        claim.pop("observations")
        self.assertEqual(evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)["result"],
                         "insufficient")

    def test_old_task_without_contract_is_unevaluated(self):
        got = evaluate(claim_for(TARGETS), None, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got, {"result": "unevaluated"})

    def test_samples_parse_and_match_evaluate(self):
        samples = IDV_DIR / "samples"
        manifest = json.loads((samples / "manifest.json").read_text())
        self.assertEqual(manifest["schema"], "idv.manifest/v1")
        claim = json.loads((samples / "claim-v2-pass.json").read_text())
        self.assertEqual(claim["schema"], "idv.claim/v2")
        legacy = json.loads((samples / "claim-v1-legacy.json").read_text())
        self.assertEqual(legacy["schema"], "idv.claim/v1")
        pins = (digest(CONTRACT), digest(manifest))
        report_pass = json.loads((samples / "report-pass.json").read_text())
        self.assertEqual(report_pass["schema"], "idv.report/v1")
        self.assertEqual(evaluate(claim, CONTRACT, pins, 1000, manifest=manifest), report_pass)
        report_fail = json.loads((samples / "report-fail-wrong-api.json").read_text())
        bad_claim = json.loads((samples / "claim-v2-fail-wrong-api.json").read_text())
        self.assertEqual(evaluate(bad_claim, CONTRACT, pins, 1000, manifest=manifest), report_fail)
        recheck = json.loads((samples / "recheck-after-fix.json").read_text())
        self.assertEqual(recheck["result"], "pass")
        self.assertEqual(recheck["first_failure"]["result"], "fail")
        fresh = dict(bad_claim, observations=probe.probe_synthetic(manifest["targets"], 2000))
        self.assertEqual(recheck_only(report_fail, fresh, CONTRACT, pins, 2000, manifest), recheck)
        unevaluated = json.loads((samples / "report-unevaluated.json").read_text())
        self.assertEqual(unevaluated, {"result": "unevaluated"})

    def test_report_exports_no_raw_observation_text_or_environment(self):
        claim = claim_for(TARGETS)
        got = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
        text = json.dumps(got, sort_keys=True)
        for forbidden in ("verifier", "builder", "browser", "runtime", '"local"',
                          "environment", "actor", "source"):
            self.assertNotIn(forbidden, text, forbidden)
        for key in ORDER:
            self.assertEqual(set(got["checks"][key]),
                             {"result", "reason", "expected", "observed", "evidence"})
        # evidence ids survive as fixed fields
        self.assertEqual(got["checks"]["web"]["evidence"], "P1")


class Verdicts(unittest.TestCase):
    """V04 (#126): three states, version invalidation propagation, recheck and read-only."""

    def test_three_state_priority(self):
        # fail beats insufficient: API failed, quote dependency insufficient.
        got = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got["checks"]["api"]["result"], "fail")
        self.assertEqual(got["checks"]["quote"]["result"], "insufficient")
        self.assertEqual(got["checks"]["quote"]["reason"], "dependency")
        self.assertEqual(got["result"], "fail")
        # insufficient beats pass: web and api pass, quote missing.
        claim = claim_for(TARGETS)
        claim["observations"] = [o for o in claim["observations"] if o["id"] != "quote"]
        got = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got["checks"]["web"]["result"], "pass")
        self.assertEqual(got["checks"]["api"]["result"], "pass")
        self.assertEqual(got["result"], "insufficient")
        # All pass only when every check passes.
        self.assertEqual(evaluate(claim_for(TARGETS), CONTRACT, PINS, 1000, manifest=MANIFEST)["result"], "pass")

    def test_version_change_invalidates_only_bound_checks(self):
        # API runs the old revision: web stays pass, api fails, quote (dependent) insufficient.
        got = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got["checks"]["web"]["result"], "pass")
        self.assertEqual(got["checks"]["api"]["result"], "fail")
        self.assertEqual(got["checks"]["api"]["reason"], "mismatch")
        self.assertEqual(got["checks"]["quote"]["result"], "insufficient")
        self.assertEqual(got["checks"]["quote"]["reason"], "dependency")
        self.assertEqual(got["recheck"], ["api", "quote"])
        self.assertNotIn("web", got["recheck"])

    def test_incompatible_pair_fails(self):
        claim = claim_for(TARGETS)
        claim["observations"][2]["value"] = 240
        claim["observations"][2]["versions"] = {"web": WEB_USD, "api": API_120}
        got = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
        self.assertEqual(got["checks"]["web"]["result"], "pass")
        self.assertEqual(got["checks"]["api"]["result"], "pass")
        self.assertEqual(got["checks"]["quote"]["result"], "fail")
        self.assertEqual(got["checks"]["quote"]["reason"], "incompatible")
        self.assertEqual(got["result"], "fail")
        self.assertEqual(got["recheck"], ["quote"])

    def test_evaluate_is_read_only_and_keeps_closed_state(self):
        claim = claim_for({"web": WEB, "api": API_OLD})
        closed = {"task": "quote-1", "state": "closed", "closed_at": "2026-12-23T10:00:00Z",
                  "closed_by": "release-owner"}
        before = (json.dumps(claim, sort_keys=True), json.dumps(closed, sort_keys=True),
                  json.dumps(CONTRACT, sort_keys=True), json.dumps(MANIFEST, sort_keys=True))
        report_doc = evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
        safe = deepcopy(claim)
        after = (json.dumps(safe, sort_keys=True), json.dumps(closed, sort_keys=True),
                 json.dumps(CONTRACT, sort_keys=True), json.dumps(MANIFEST, sort_keys=True))
        self.assertEqual(before, after)
        self.assertTrue(report_doc["closed_state_unchanged"])
        self.assertEqual(closed["state"], "closed")

    def test_evaluate_does_not_write_files(self):
        claim = claim_for(TARGETS)
        with tempfile.TemporaryDirectory(prefix="idv-readonly-") as tmp:
            tmp = Path(tmp)
            (tmp / "claim.json").write_text(json.dumps(claim))
            before = {p.name: (p.stat().st_mtime_ns, p.read_bytes()) for p in tmp.iterdir()}
            evaluate(claim, CONTRACT, PINS, 1000, manifest=MANIFEST)
            after = {p.name: (p.stat().st_mtime_ns, p.read_bytes()) for p in tmp.iterdir()}
            self.assertEqual(before, after)

    def test_recheck_only_keeps_first_failure_and_untouched_checks(self):
        first = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        snapshot = deepcopy(first)
        record = recheck_only(first, claim_for(TARGETS, 1100), CONTRACT, PINS, 1100, MANIFEST)
        self.assertEqual(first, snapshot)  # the first report is not modified
        self.assertNotIn("first_failure", first)
        self.assertEqual(record["result"], "pass")
        self.assertEqual(record["recheck"], [])
        self.assertEqual(record["rechecked"], ["api", "quote"])
        self.assertEqual(record["checks"]["web"]["result"], first["checks"]["web"]["result"])
        self.assertEqual(record["first_failure"]["result"], "fail")
        self.assertEqual(record["first_failure"]["checks"]["api"],
                         {"result": "fail", "reason": "mismatch"})
        self.assertEqual(record["first_failure"]["recheck"], ["api", "quote"])
        self.assertTrue(record["closed_state_unchanged"])
        # Recheck with an unfixed API still fails, and keeps the first failure.
        still = recheck_only(first, claim_for({"web": WEB, "api": API_OLD}, 1100),
                             CONTRACT, PINS, 1100, MANIFEST)
        self.assertEqual(still["result"], "fail")
        self.assertEqual(still["checks"]["api"]["result"], "fail")
        self.assertEqual(still["first_failure"]["result"], "fail")
        # A recheck of a recheck keeps the original failure, not the later one.
        last = recheck_only(still, claim_for(TARGETS, 1200), CONTRACT, PINS, 1200, MANIFEST)
        self.assertEqual(last["result"], "pass")
        self.assertEqual(last["first_failure"], record["first_failure"])

    def test_recheck_refuses_bare_values(self):
        first = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        for bare in ({"api": API, "quote": 200}, {}, None, 200):
            got = recheck_only(first, bare, CONTRACT, PINS, 1100, MANIFEST)
            self.assertEqual((got["result"], got["reason"]), ("insufficient", "binding"), bare)

    def test_recheck_never_turns_a_rejected_value_into_a_pass(self):
        cases = {case["id"]: case for case in blind.load_holdout()[0]}
        for case_id in ("H08-stale-observation", "H09-wrong-environment", "H11-self-certified"):
            case = cases[case_id]
            claim, manifest, now = case["claim"], case["manifest"], case["now"]
            pins = (digest(CONTRACT), digest(manifest))
            first = evaluate(claim, CONTRACT, pins, now, manifest=manifest)
            self.assertEqual(first["result"], "insufficient", case_id)
            got = recheck_only(first, claim, CONTRACT, pins, now, manifest)
            self.assertEqual(got["result"], "insufficient", case_id)
            if case_id != "H08-stale-observation":  # observed again, still the wrong source
                rows = [dict(row, at=now + 10) for row in claim["observations"]]
                got = recheck_only(first, dict(claim, observations=rows), CONTRACT, pins,
                                   now + 10, manifest)
                self.assertEqual(got["result"], "insufficient", case_id)
                self.assertIn("provenance", [c["reason"] for c in got["checks"].values()])

    def test_recheck_refuses_a_replayed_old_row(self):
        first = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        for at in (990, 1000):  # valid for evaluate(), but not observed after the first report
            old = claim_for(TARGETS, at)
            self.assertEqual(evaluate(old, CONTRACT, PINS, 1100, manifest=MANIFEST)["result"], "pass")
            got = recheck_only(first, old, CONTRACT, PINS, 1100, MANIFEST)
            self.assertEqual((got["result"], got["recheck"]), ("insufficient", ["api", "quote"]))
            self.assertEqual(got["checks"]["api"]["reason"], "time")
        mixed = claim_for(TARGETS, 1100)
        mixed["observations"][2]["at"] = 1000
        got = recheck_only(first, mixed, CONTRACT, PINS, 1100, MANIFEST)
        self.assertEqual((got["result"], got["recheck"]), ("insufficient", ["quote"]))
        # An old row beside a new one is still a conflict, not something to drop.
        both = claim_for(TARGETS, 1100)
        both["observations"].append(claim_for(TARGETS, 1000)["observations"][1])
        got = recheck_only(first, both, CONTRACT, PINS, 1100, MANIFEST)
        self.assertEqual(got["checks"]["api"]["reason"], "ambiguous")
        # Web passed before; its row may be the old one while it is within max_age.
        kept = claim_for(TARGETS, 1100)
        kept["observations"][0]["at"] = 1000
        self.assertEqual(recheck_only(first, kept, CONTRACT, PINS, 1100, MANIFEST)["result"], "pass")

    def test_recheck_requires_the_first_reports_contract_and_manifest(self):
        first = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        contract = dict(deepcopy(CONTRACT), max_age_seconds=900)
        manifest = dict(MANIFEST, pinned_at=1050)
        claim = claim_for(TARGETS, 1100)
        for c, m in ((contract, MANIFEST), (CONTRACT, manifest)):
            pins = (digest(c), digest(m))
            fresh = dict(claim, manifest=m)
            self.assertEqual(evaluate(fresh, c, pins, 1100, manifest=m)["result"], "pass")
            got = recheck_only(first, fresh, c, pins, 1100, m)
            self.assertEqual((got["result"], got["reason"]), ("insufficient", "binding"))
        # A first report that never bound to a contract cannot be rechecked.
        unbound = evaluate(claim, contract, PINS, 1100, manifest=MANIFEST)
        got = recheck_only(unbound, claim, CONTRACT, PINS, 1100, MANIFEST)
        self.assertEqual((got["result"], got["reason"]), ("insufficient", "binding"))


class ReportAndBlind(unittest.TestCase):
    """V05 (#127): delivery summary, two-round blind test and repair scenario."""

    def test_report_summary_has_conditions_verdict_recheck_and_owner(self):
        got = evaluate(claim_for({"web": WEB, "api": API_OLD}), CONTRACT, PINS, 1000, manifest=MANIFEST)
        text = report.render(got)
        self.assertIn("交付验收单", text)
        self.assertIn("条件 | 期望 | 独立观察 | 判定与动作", text)
        for label in ("前端版本", "后端版本", "双人报价"):
            self.assertIn(label, text)
        self.assertIn("总体结论：不通过", text)
        self.assertIn("最小复查范围：后端版本, 双人报价", text)
        self.assertIn("谁处理：发布负责人", text)
        self.assertIn("引用 P1", text)
        # Human text never leaks raw actor/environment values.
        self.assertNotIn("verifier", text)
        self.assertNotIn('"local"', text)
        passed = report.render(evaluate(claim_for(TARGETS), CONTRACT, PINS, 1000, manifest=MANIFEST))
        self.assertIn("总体结论：通过", passed)
        self.assertIn("最小复查范围：无需复查", passed)
        unevaluated = report.render(evaluate(claim_for(TARGETS), None, PINS, 1000, manifest=MANIFEST))
        self.assertIn("未评估", unevaluated)
        doc = report.summary_doc(got)
        self.assertEqual(doc["schema"], "idv.delivery/v1")
        self.assertEqual(doc["report"], got)

    def test_report_cli_sample(self):
        proc = subprocess.run(
            [sys.executable, "-B", str(VERIFIER_DIR / "report.py"), "--sample"],
            capture_output=True, text=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("总体结论：不通过", proc.stdout)
        self.assertIn("最小复查范围：后端版本, 双人报价", proc.stdout)

    def test_blind_results_on_disk_are_twelve_of_twelve_twice(self):
        results = VERIFIER_DIR / "results"
        one = json.loads((results / "blind-round1.json").read_text())
        two = json.loads((results / "blind-round2.json").read_text())
        summary = json.loads((results / "blind-summary.json").read_text())
        repair = json.loads((results / "repair.json").read_text())
        self.assertEqual(one["hits"], 12)
        self.assertEqual(two["hits"], 12)
        self.assertEqual(summary["cases"], 12)
        self.assertEqual(summary["rounds"], 2)
        self.assertEqual(summary["hits"], 24)
        self.assertEqual(summary["total"], 24)
        self.assertTrue(summary["agreement"])
        self.assertEqual(summary["disagreements"], [])
        for a, b in zip(one["cases"], two["cases"]):
            self.assertEqual(a["id"], b["id"])
            self.assertTrue(a["hit"] and b["hit"], a["id"])
            self.assertEqual(a["got"], b["got"], a["id"])
        self.assertTrue(repair["ok"])
        self.assertEqual(repair["case"], "H04-wrong-api-revision")
        self.assertEqual(repair["rechecked"], ["api", "quote"])
        self.assertEqual(repair["final"]["result"], "pass")
        self.assertEqual(repair["first_failure"]["result"], "fail")
        self.assertEqual(repair["first_failure"]["recheck"], ["api", "quote"])

    def test_blind_runner_is_deterministic_and_asserts_its_line(self):
        with tempfile.TemporaryDirectory(prefix="idv-blind-test-") as tmp:
            buf = io.StringIO()
            with redirect_stdout(buf):
                code = blind.main(["--python", sys.executable, "--out-dir", tmp])
            self.assertEqual(code, 0)
            last = buf.getvalue().strip().splitlines()[-1]
            self.assertEqual(last, "idv-blind-ok cases=12 rounds=2 hits=24/24")
            again = subprocess.run(
                [sys.executable, "-B", str(VERIFIER_DIR / "blind.py"),
                 "--python", sys.executable, "--out-dir", tmp],
                capture_output=True, text=True)
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertEqual(again.stdout.strip().splitlines()[-1], last)
            first = (Path(tmp) / "blind-round1.json").read_text()
            fresh = (VERIFIER_DIR / "results" / "blind-round1.json").read_text()
            self.assertEqual(first, fresh)

    def test_blind_runner_stops_on_a_wrong_answer_key(self):
        cases, key, contract = blind.load_holdout()
        broken = deepcopy(key)
        broken[0]["expected"]["result"] = "fail"
        with tempfile.TemporaryDirectory(prefix="idv-blind-break-") as tmp:
            buf = io.StringIO()
            with redirect_stdout(buf):
                code = blind.main(["--python", sys.executable, "--out-dir", tmp])
            self.assertEqual(code, 0)  # sanity: the real key passes
        # Simulate a mismatch directly against one_round.
        doc, _ = blind.one_round(1, cases, broken, contract, sys.executable)
        self.assertEqual(doc["hits"], 11)
        self.assertFalse(doc["cases"][0]["hit"])


class _Result(unittest.TextTestResult):
    def addSuccess(self, test):
        super().addSuccess(test)
        print("ok - %s" % test.id().split(".", 2)[-1])

    def addFailure(self, test, err):
        super().addFailure(test, err)
        print("not ok - %s" % test.id().split(".", 2)[-1])

    def addError(self, test, err):
        super().addError(test, err)
        print("not ok - %s" % test.id().split(".", 2)[-1])


if __name__ == "__main__":
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    suite = unittest.TestSuite()
    for group in loader:
        for test in group:
            suite.addTest(test)
    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=0, resultclass=_Result)
    result = runner.run(suite)
    total = result.testsRun
    passed = total - len(result.failures) - len(result.errors)
    print("idv verifier tests: %d/%d passed" % (passed, total))
    sys.exit(0 if not result.failures and not result.errors else 1)
