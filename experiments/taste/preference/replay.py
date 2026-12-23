#!/usr/bin/env python3
"""Taste RSI T08 (#148): offline replay of the synthetic sample scenario.

Runs the full preference test suite, loads the synthetic scenario (two users, two projects, a
public sample) into a fresh temporary store twice (asserting deterministic digests), and checks
the acceptance facts of #148 on the stored state. Prints `ok - ...` lines and one assertable last
line:

    taste-preference-ok tests=N/N scenarios=K

No network, no model calls, no wall clock (fixed instants), never the real ~/.harness.
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PREF_DIR = HERE
TASTE_DIR = os.path.dirname(HERE)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

from preference import exposure as exposure_mod  # noqa: E402
from preference import model  # noqa: E402
from preference.store import PreferenceStore  # noqa: E402

PYTHON = sys.executable


def _store_digest(root):
    """Canonical digest over every file in the store (relative path -> sha256)."""
    entries = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        for name in sorted(filenames):
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            with open(full, "rb") as handle:
                data = handle.read()
            entries.append([rel, model.sha256_hex(data)])
    return model.canonical_digest({"files": entries})


def _build(now="2026-12-01T09:00:00Z"):
    root = tempfile.mkdtemp(prefix="taste-pref-replay-")
    store = PreferenceStore(root)
    proc = subprocess.run(
        [PYTHON, "-B", os.path.join(HERE, "samples", "scenario.py"), root, "--now", now],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError("scenario failed: %s\n%s" % (proc.stdout, proc.stderr))
    return root, store, json.loads(proc.stdout)


def run_scenario_checks(now="2026-12-01T09:00:00Z"):
    """Run the scenario checks; returns (checks, digest). Raises AssertionError on a failed check."""
    checks = []
    root, store, summary = _build(now)
    try:
        first_digest = _store_digest(root)
        # second independent build must be identical (deterministic ids and content)
        root2, _store2, _summary2 = _build(now)
        try:
            second_digest = _store_digest(root2)
        finally:
            shutil.rmtree(root2, ignore_errors=True)
        if first_digest != second_digest:
            raise AssertionError("store digest changed across two builds: %s vs %s" % (first_digest, second_digest))
        checks.append("deterministic store digest=%s" % first_digest[:12])

        # 1. user/scope isolation: u1's brief never sees u2's preference; proj-a's never sees proj-b's
        brief_u1_a = store.brief("web_hero", "proj-a", "u1", now=now, task_id="task-1")
        ids_u1_a = {item["id"] for item in brief_u1_a["items"]}
        brief_u2_a = store.brief("web_hero", "proj-a", "u2", now=now)
        ids_u2_a = {item["id"] for item in brief_u2_a["items"]}
        # project-scope standards are shared by everyone in the project; user-scope records are not
        user_ids = {item["id"] for item in brief_u1_a["items"] if item.get("scene_scope", item.get("scope")) == "user"}
        other_user_ids = {item["id"] for item in brief_u2_a["items"] if item.get("scene_scope", item.get("scope")) == "user"}
        if user_ids & other_user_ids:
            raise AssertionError("u1 and u2 share user-scope preferences: %s" % (user_ids & other_user_ids))
        if not user_ids or not other_user_ids:
            raise AssertionError("each user should have their own user-scope preferences")
        checks.append("users isolated u1=%d u2=%d shared_project=%d" % (len(user_ids), len(other_user_ids), len(ids_u1_a & ids_u2_a)))

        # proj-a's user-only record (brutalism inferred) and task constraint (liquid-glass) stay in proj-a
        brief_u1_b = store.brief("web_hero", "proj-b", "u1", now=now, task_id="task-1")
        subjects_b = {item["subject"] for item in brief_u1_b["items"]}
        ids_b = {item["id"] for item in brief_u1_b["items"]}
        if "skeuomorphism" not in subjects_b:
            raise AssertionError("u1's proj-b preference missing from proj-b brief: %s" % subjects_b)
        if "brutalism" in subjects_b or "liquid-glass" in subjects_b:
            raise AssertionError("proj-a user-scope records leaked into proj-b: %s" % subjects_b)
        if "skeuomorphism" in {item["subject"] for item in brief_u1_a["items"]}:
            raise AssertionError("proj-b preference leaked into proj-a brief")
        # proj-b's project standard is visible in proj-b and the proj-a standard is not
        proj_a_standard_ids = {p["id"] for p in store.read_namespace("project", "proj-a", "proj-a")["preferences"]}
        proj_b_standard_ids = {p["id"] for p in store.read_namespace("project", "proj-b", "proj-b")["preferences"]}
        if (ids_u1_a & proj_b_standard_ids) or (ids_b & proj_a_standard_ids):
            raise AssertionError("project standard leaked across projects")
        if not (ids_b & proj_b_standard_ids):
            raise AssertionError("proj-b project standard missing from proj-b brief")
        checks.append("projects isolated proj-a!=proj-b")

        # 2. brief ordering: explicit_requirement first, inferred_preference last with confidence
        order = [item["kind"] for item in brief_u1_a["items"]]
        expected_order = ["explicit_requirement", "task_constraint", "project_standard", "inferred_preference"]
        collapsed = []
        for kind in order:
            if not collapsed or collapsed[-1] != kind:
                collapsed.append(kind)
        if collapsed != expected_order:
            raise AssertionError("brief order wrong: %s (collapsed %s)" % (order, collapsed))
        inferred_items = brief_u1_a["sections"]["inferred_preference"]
        if not inferred_items or all("effective_confidence" not in item for item in inferred_items):
            raise AssertionError("inferred preference lacks confidence")
        checks.append("brief order=%s inferred_low=%s" % ("<".join(order), inferred_items[0]["effective_confidence"]))

        # 3. unauthorized brief reads no stored preferences
        unauth = store.brief("web_hero", "proj-a", "u1", now=now, authorized=False, current_constraints=[{"subject": "glassmorphism", "polarity": "avoid"}])
        if unauth["read_stored"] or unauth["stored_preferences_read"] != 0 or len(unauth["items"]) != 1:
            raise AssertionError("unauthorized brief read stored preferences: %r" % (unauth,))
        checks.append("unauthorized brief uses current call only")

        # 4. exposure: generated (not shown) never counts; only shown counts
        score = store.exposure_score("glassmorphism", "web_hero", now, scope="user", owner_id="u1", project_id="proj-a")
        if score <= 0:
            raise AssertionError("shown exposures should count")
        generated = [e for e in store.read_namespace("user", "u1", "proj-a")["exposures"] if e["action"] == "generated"]
        if not generated or any(e["counts_as_exposure"] for e in generated):
            raise AssertionError("generated event counted as exposure")
        checks.append("shown-only exposure score=%.4f" % score)

        # 5. one rejection does not lower the professional judgment of the work
        score_before = store.professional_score("glassmorphism")
        if score_before.get("score") != 78.0:
            raise AssertionError("professional score changed: %r" % (score_before,))
        checks.append("professional judgment independent score=%.1f" % score_before["score"])

        # 6. brand consistency is not fatigue
        fatigue = store.exposure("brand-system", "settings_page", now, user_id="u1", project_id="proj-a")["fatigue"]
        if fatigue["flagged"] or fatigue["status"] != "brand_consistent_only":
            raise AssertionError("brand consistency flagged as fatigue: %r" % (fatigue,))
        checks.append("brand consistency not fatigue status=%s" % fatigue["status"])

        # 7. expired preference excluded; revoked excluded; re-explore shows a low-confidence candidate
        brief_u1_a_no_task = store.brief("web_hero", "proj-a", "u1", now="2026-12-11T00:00:00Z")
        neub = [i for i in brief_u1_a_no_task["items"] if i["subject"] == "neubrutalism"]
        if neub:
            raise AssertionError("expired preference still influencing brief: %r" % (neub,))
        brief_mobile = store.brief("mobile_sheet", "proj-a", "u1", now=now)
        revoked_id = summary["records"]["revoked"]
        if any(i["id"] == revoked_id for i in brief_mobile["items"]):
            raise AssertionError("revoked preference still in brief: %s" % revoked_id)
        if brief_mobile["excluded"].get("revoked", 0) < 1:
            raise AssertionError("revoked preference not counted as excluded: %r" % (brief_mobile["excluded"],))
        candidates = [c for c in brief_mobile["exploration_candidates"] if c["subject"] == "glassmorphism"]
        if not candidates or candidates[0]["confidence"] >= 0.2:
            raise AssertionError("reexplore candidate missing or not low confidence: %r" % (candidates,))
        checks.append("expiry+revoke+reexplore ok candidate_confidence=%.1f" % candidates[0]["confidence"])

        # 8. public sample isolated: its preference never appears in a user's brief
        public_items = [i for i in brief_u1_a["items"] if i.get("scope") == "public_sample"]
        if public_items:
            raise AssertionError("public sample leaked into user brief: %r" % (public_items,))
        public_ns = store.read_namespace("public_sample")
        if not public_ns["preferences"]:
            raise AssertionError("public sample missing")
        checks.append("public sample isolated")
        return checks, first_digest, summary
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    scenario_only = "--scenario-only" in argv  # used by the test suite to avoid recursing into itself
    tests_total = 0
    tests_passed = 0
    if not scenario_only:
        proc = subprocess.run(
            [PYTHON, "-B", os.path.join(PREF_DIR, "tests", "test_preference.py")],
            capture_output=True, text=True,
            env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
        )
        tests_output = proc.stdout
        summary_line = ""
        for line in tests_output.splitlines():
            if line.startswith("ok - ") or line.startswith("not ok - "):
                print(line)
            if line.startswith("taste preference tests: "):
                summary_line = line
        if proc.returncode != 0 or not summary_line:
            print("not ok - test suite failed:\n%s\n%s" % (proc.stdout, proc.stderr))
            print("taste-preference-failed reason=tests")
            return 1
        counts = summary_line.split(": ", 1)[1].strip()
        passed_text, total_text = counts.split("/", 1)
        tests_passed = int(passed_text)
        tests_total = int(total_text.split(" ")[0])
        if tests_passed != tests_total:
            print("not ok - not every test passed: %s" % summary_line)
            print("taste-preference-failed reason=tests")
            return 1

    try:
        checks, digest, summary = run_scenario_checks()
    except AssertionError as exc:
        print("not ok - %s" % exc)
        print("taste-preference-failed reason=scenario")
        return 1
    except Exception as exc:  # noqa: BLE001
        print("not ok - scenario error: %r" % (exc,))
        print("taste-preference-failed reason=scenario")
        return 1
    for check in checks:
        print("ok - scenario %s" % check)

    # Replay the exposure scoring through the CLI too (one end-to-end call).
    root = tempfile.mkdtemp(prefix="taste-pref-cli-")
    try:
        subprocess.run([PYTHON, "-B", os.path.join(HERE, "samples", "scenario.py"), root, "--now", "2026-12-01T09:00:00Z"],
                       check=True, capture_output=True, text=True)
        cli = subprocess.run(
            [PYTHON, "-B", os.path.join(PREF_DIR, "pref.py"), "brief", "--store", root,
             "--now", "2026-12-01T09:00:00Z", "--scene", "web_hero", "--project", "proj-a",
             "--user", "u1", "--task", "task-1", "--json"],
            capture_output=True, text=True,
        )
        if cli.returncode != 0:
            raise AssertionError("cli brief failed: %s" % (cli.stderr or cli.stdout))
        doc = json.loads(cli.stdout)
        kinds = [i["kind"] for i in doc["items"]]
        collapsed = []
        for kind in kinds:
            if not collapsed or collapsed[-1] != kind:
                collapsed.append(kind)
        if collapsed != ["explicit_requirement", "task_constraint", "project_standard", "inferred_preference"]:
            raise AssertionError("cli brief order wrong: %r" % (kinds,))
        print("ok - scenario cli_brief items=%d" % len(doc["items"]))
    finally:
        shutil.rmtree(root, ignore_errors=True)

    scenarios = 8
    if scenario_only:
        print("taste-preference-scenario-ok scenarios=%d digest=%s" % (scenarios, digest[:12]))
    else:
        print("taste-preference-ok tests=%d/%d scenarios=%d digest=%s" % (tests_total, tests_total, scenarios, digest[:12]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
