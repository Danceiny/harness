#!/usr/bin/env python3
"""Offline tests for the RSI-007 Gear ACE adapter (Python standard library only).

Run by rust/tests/rsi007.rs with --bin <built harness>:
  test_adapter.py --bin <harness> [--repo-root <checkout>]

Covers:
  * committed results under experiments/rsi-007/results/{real,fixture}: comparison shape and
    the real-vs-simulated labels, manifests schema, and `harness rsi check` against
    the committed evidence metadata restored into a scratch HARNESS_HOME;
  * playbook front-matter round trip and the ACE delta merge (when Gear is importable);
  * the failure-degradation path end to end (no Gear needed): `--mode fallback` writes a
    checkable candidate;
  * the offline fixture comparison end to end when Gear 0.2.5 is importable (skipped with a
    message otherwise) — no network, no model call, no cargo build.

Prints one summary line `rsi007 tests: passed/total` at the end; exits 1 on any failure.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from common import HANG_SECONDS  # noqa: E402

EXP = HERE.parent
REPO_DEFAULT = EXP.parents[1]

RESULTS = []
FAILURES = []


def check(name: str, cond: bool, detail: str = "") -> None:
    RESULTS.append(name)
    if cond:
        print(f"ok - {name}")
    else:
        FAILURES.append(f"{name}: {detail}")
        print(f"not ok - {name}: {detail}")


def run(argv: list[str], cwd: Path | None = None, env: dict | None = None, timeout: int = 2 * HANG_SECONDS):
    return subprocess.run(argv, cwd=str(cwd) if cwd else None, env=env, capture_output=True, text=True, timeout=timeout)


def restore_evidence_home(kind: str, home: Path, repo: Path) -> int:
    """Copy committed evidence meta.json files into a scratch HARNESS_HOME the way rsi check reads them."""
    src = repo / f"experiments/rsi-007/results/{kind}/evidence"
    count = 0
    for meta in sorted(src.glob("*.meta.json")):
        data = json.loads(meta.read_text(encoding="utf-8"))
        eid = data["id"]
        day = f"{eid[2:6]}-{eid[6:8]}-{eid[8:10]}"
        dst = home / "engineers/default/evidence/rsi007" / day / eid
        dst.mkdir(parents=True, exist_ok=True)
        shutil.copy2(meta, dst / "meta.json")
        count += 1
    return count


def scratch_env(home: Path) -> dict:
    return {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(home), "HARNESS_HOME": str(home),
            "LANG": "en_US.UTF-8", "TZ": "UTC"}


def test_committed_results(repo: Path, harness: str) -> None:
    for kind, expect_simulated in (("real", False), ("fixture", True)):
        base = repo / f"experiments/rsi-007/results/{kind}"
        comp_path = base / "comparison.json"
        check(f"comparison_{kind}_exists", comp_path.is_file(), str(comp_path))
        if not comp_path.is_file():
            continue
        comp = json.loads(comp_path.read_text(encoding="utf-8"))
        check(f"comparison_{kind}_simulated_flag", comp.get("simulated") is expect_simulated, str(comp.get("simulated")))
        arms = {a["arm"]: a for a in comp.get("arms", [])}
        check(f"comparison_{kind}_two_arms", set(arms) == {"direct-proposal", "ace"}, str(set(arms)))
        check(f"comparison_{kind}_note_mentions_label",
              ("SIMULATED" in comp.get("note", "")) if expect_simulated else ("REAL" in comp.get("note", "")),
              comp.get("note", "")[:80])
        for arm in ("ace", "direct-proposal"):
            row = arms.get(arm, {})
            check(f"comparison_{kind}_{arm}_rsi_check_ok", row.get("rsi_check_ok") is True, str(row.get("rsi_check_ok")))
            check(f"comparison_{kind}_{arm}_human_interventions_zero", row.get("human_interventions") == 0)
            check(f"comparison_{kind}_{arm}_has_cost", isinstance(row.get("total_model_cost_usd"), (int, float)))
        home = Path(tempfile.mkdtemp(prefix=f"rsi007-{kind}-"))
        try:
            copied = restore_evidence_home(kind, home, repo)
            check(f"committed_evidence_{kind}_restorable", copied > 0, f"{copied} metas")
            for arm in ("ace", "direct"):
                cand = base / arm / "candidate"
                manifest = json.loads((cand / "manifest.json").read_text(encoding="utf-8"))
                check(f"manifest_{kind}_{arm}_schema", manifest.get("schema") == "harness.rsi.candidate/v0")
                check(f"manifest_{kind}_{arm}_target", manifest.get("targets") == ["playbook:testing"], str(manifest.get("targets")))
                check(f"manifest_{kind}_{arm}_evidence_lists",
                      bool(manifest.get("bad_evidence")) and bool(manifest.get("good_evidence")))
                check(f"manifest_{kind}_{arm}_simulated_flag",
                      manifest.get("experiment", {}).get("simulated") is expect_simulated)
                done = run([harness, "rsi", "check", str(cand)], env=scratch_env(home))
                check(f"rsi_check_{kind}_{arm}", done.returncode == 0, (done.stdout + done.stderr).strip()[:200])
        finally:
            shutil.rmtree(home, ignore_errors=True)


def gear_importable() -> tuple[bool, str]:
    try:
        from gear.algorithms.ace import ACE  # noqa: F401
        from gear.memory.playbook import MergePlaybook  # noqa: F401
        return True, ""
    except Exception as exc:  # noqa: BLE001
        return False, f"{type(exc).__name__}: {exc}"


def test_playbook_round_trip(repo: Path) -> None:
    import gear_ace_adapter as g
    full = (repo / "rust/data/playbooks/testing.md").read_text(encoding="utf-8")
    body = g.playbook_body(full)
    check("playbook_body_starts_at_title", body.startswith("# The Testing Ladder"))
    check("playbook_front_matter_round_trip", g.with_front_matter(full, body) == full)
    added = g.with_front_matter(full, body + "\n\n## Learned playbook\n- Run one narrow test.\n")
    check("playbook_learned_section_keeps_front_matter",
          added.startswith("---\nname: testing\n") and added.endswith("- Run one narrow test.\n"))
    gear_py = find_gear_python()
    if gear_py and gear_py not in sys.path:
        sys.path.insert(0, gear_py)
    ok, why = gear_importable()
    if not ok:
        print(f"skip - gear_delta_merge (Gear 0.2.5 not importable: {why})")
        return
    from gear.memory.playbook import MergePlaybook
    from direct_proposal import apply_delta
    text, entries = apply_delta(body, {"add": ["Run one narrow test."], "replace": [], "remove": []}, MergePlaybook())
    check("gear_delta_merge_adds_entry", "## Learned playbook" in text and "Run one narrow test." in text, text[-120:])
    check("gear_delta_merge_returns_entry_with_id", len(entries) == 1 and entries[0]["id"].startswith("entry_"))
    text2, entries2 = apply_delta(body, {"add": ["Run one narrow test."], "replace": [], "remove": []}, MergePlaybook())
    check("gear_delta_merge_is_deterministic", entries == entries2 and text == text2)


def test_fallback_path(repo: Path, harness: str) -> None:
    tmp = Path(tempfile.mkdtemp(prefix="rsi007-fallback-"))
    try:
        out = tmp / "run"
        env = {**os.environ, "PYTHONPATH": ""}
        done = run([sys.executable, str(HERE / "gear_ace_adapter.py"), "--mode", "fallback",
                    "--out", str(out), "--harness", harness, "--fallback-reason", "test: gear unavailable"],
                   env=env)
        check("fallback_exit_ok", done.returncode == 0, (done.stdout + done.stderr)[-300:])
        report = json.loads((out / "report.json").read_text(encoding="utf-8"))
        check("fallback_report_flag", report.get("fallback") is True)
        check("fallback_rsi_check_ok", report.get("rsi_check", {}).get("ok") is True, str(report.get("rsi_check")))
        manifest = json.loads((out / "candidate" / "manifest.json").read_text(encoding="utf-8"))
        check("fallback_manifest_checkable", manifest.get("targets") == ["playbook:testing"]
              and bool(manifest.get("bad_evidence")) and bool(manifest.get("good_evidence")))
        baseline = (repo / "rust/data/playbooks/testing.md").read_text(encoding="utf-8")
        candidate = (out / "candidate" / "playbook.md").read_text(encoding="utf-8")
        check("fallback_keeps_baseline_playbook", candidate.strip() == baseline.strip())
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def find_gear_python() -> str:
    """The pinned Gear 0.2.5 python/ directory, or "" when Gear is not available here.

    RSI007_NO_GEAR=1 forces "" so a machine with Gear installed can play the CI runner's part.
    """
    if os.environ.get("RSI007_NO_GEAR") == "1":
        return ""
    for key in ("RSI007_GEAR_PYTHONPATH", "GEAR_PYTHONPATH"):
        value = os.environ.get(key)
        if value and Path(value, "gear").is_dir():
            return value
    default = Path("/tmp/rsi007-gear-pin/gear/python")
    if (default / "gear").is_dir():
        return str(default)
    return ""


def run_fixture(repo: Path, harness: str, tmp: Path, *, with_gear: bool) -> tuple[subprocess.CompletedProcess, Path]:
    """Run run_fixture.sh once, either with the pinned Gear package or with Gear forced absent."""
    out = tmp / ("fixture-gear" if with_gear else "fixture-nogear")
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONPATH", "GEAR_PYTHONPATH", "RSI007_GEAR_PYTHONPATH")}
    env["HARNESS_BIN"] = harness
    if with_gear:
        gear_py = find_gear_python()
        env["GEAR_PYTHONPATH"] = gear_py
        if gear_py:
            env["PYTHONPATH"] = gear_py
    else:
        env["RSI007_NO_GEAR"] = "1"
    done = run(["sh", str(repo / "experiments/rsi-007/fixture/run_fixture.sh"), str(out)], env=env)
    return done, out


def check_fixture_output(out: Path, *, expected_engine: str, tag: str) -> None:
    comp_path = out / "comparison.json"
    if not comp_path.is_file():
        check(f"fixture_comparison_written_{tag}", False, "comparison.json missing")
        return
    comp = json.loads(comp_path.read_text(encoding="utf-8"))
    check(f"fixture_comparison_simulated_{tag}", comp.get("simulated") is True)
    arms = {a["arm"]: a for a in comp.get("arms", [])}
    check(f"fixture_ace_improved_{tag}", arms["ace"]["outcome"] == "improved", str(arms["ace"].get("outcome")))
    check(f"fixture_ace_candidate_passes_{tag}", arms["ace"]["candidate_passed"] == 2)
    check(f"fixture_direct_candidate_passes_{tag}", arms["direct-proposal"]["candidate_passed"] == 2)
    check(f"fixture_ace_rsi_check_ok_{tag}", arms["ace"]["rsi_check_ok"] is True)
    check(f"fixture_direct_rsi_check_ok_{tag}", arms["direct-proposal"]["rsi_check_ok"] is True)
    # direct arm: 1 meta call; ACE: 2 candidate evaluations (2 rounds) and 0 model calls
    check(f"fixture_ace_search_two_candidates_{tag}", arms["ace"]["candidates_evaluated"] == 2)
    check(f"fixture_direct_one_meta_call_{tag}", arms["direct-proposal"]["meta_calls"] == 1)
    md = (out / "comparison.md").read_text(encoding="utf-8")
    check(f"fixture_markdown_says_simulated_{tag}", md.splitlines()[0].endswith("SIMULATED (fixture)"))
    ace_report = json.loads((out / "ace/report.json").read_text(encoding="utf-8"))
    direct_report = json.loads((out / "direct/report.json").read_text(encoding="utf-8"))
    check(f"fixture_ace_engine_{tag}", ace_report.get("engine") == expected_engine, str(ace_report.get("engine")))
    check(f"fixture_direct_engine_{tag}", direct_report.get("engine") == expected_engine, str(direct_report.get("engine")))
    manifest = json.loads((out / "ace/candidate/manifest.json").read_text(encoding="utf-8"))
    check(f"fixture_manifest_engine_{tag}", manifest.get("experiment", {}).get("engine") == expected_engine,
          str(manifest.get("experiment", {}).get("engine")))


def test_fixture_end_to_end(repo: Path, harness: str) -> None:
    """The offline fixture runs on a runner WITHOUT Gear installed (CI) and with Gear when present."""
    tmp = Path(tempfile.mkdtemp(prefix="rsi007-fixture-"))
    try:
        gear_py = find_gear_python()
        # 1. No Gear available (the CI runner's condition): the builtin-fixture engine must run.
        done, out = run_fixture(repo, harness, tmp, with_gear=False)
        check("fixture_run_exit_ok_no_gear", done.returncode == 0, (done.stdout + done.stderr)[-400:])
        check_fixture_output(out, expected_engine="builtin-fixture", tag="builtin")
        # 2. With the pinned Gear package when this machine has it: the real ACE state machine runs.
        if gear_py or gear_importable()[0]:
            done, out = run_fixture(repo, harness, tmp, with_gear=True)
            check("fixture_run_exit_ok_gear", done.returncode == 0, (done.stdout + done.stderr)[-400:])
            check_fixture_output(out, expected_engine="gear-0.2.5", tag="gear")
        else:
            print("skip - fixture_with_gear (pinned Gear 0.2.5 not available; builtin-fixture path tested above)")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", required=True, help="built harness binary")
    parser.add_argument("--repo-root", default=str(REPO_DEFAULT))
    args = parser.parse_args()
    repo = Path(args.repo_root).resolve()
    harness = str(Path(args.bin).resolve())
    if not Path(harness).is_file():
        raise SystemExit(f"harness binary not found: {harness}")
    test_committed_results(repo, harness)
    test_playbook_round_trip(repo)
    test_fallback_path(repo, harness)
    test_fixture_end_to_end(repo, harness)
    passed = len(RESULTS) - len(FAILURES)
    for failure in FAILURES:
        print(f"FAIL - {failure}")
    print(f"rsi007 tests: {passed}/{len(RESULTS)}")
    return 0 if not FAILURES else 1


if __name__ == "__main__":
    raise SystemExit(main())
