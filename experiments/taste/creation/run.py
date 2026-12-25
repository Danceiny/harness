#!/usr/bin/env python3
"""Taste RSI T11 (#151): end-to-end creation run (briefs -> equal-budget blind comparison -> decision).

`run_creation(now, seed, judge_name, critic_name, ...)`:
  1. Load the frozen tasks, preference profile, trend judgments and manifest (sha256 checked).
  2. For each task build the `plain` and `trend` briefs (and the `no_profile` brief for tasks
     whose profile is not authorized), using the playbook loader, the T08 preference store (for
     authorized profiles) and the T07 trend judgment as environment-only context.
  3. Run `compare.run_comparison` with the same absolute budget caps for both arms.
  4. Apply `decide.decide_injection` to the comparison result.

Also writes the frozen results under `results/` when asked (`write_results=True`):
  results/briefs.json, results/comparison.json, results/decision.json, results/summary.json.

Offline, stdlib only, Python 3.9 compatible, deterministic, no wall clock.
"""
from __future__ import annotations

import json
import os

import brief as brief_mod
import compare as compare_mod
import decide as decide_mod
import judge as judge_mod
import playbook as playbook_mod
import preferences as preferences_mod
import protocol

HERE = os.path.dirname(os.path.abspath(__file__))
TASKS_DIR = os.path.join(HERE, "tasks")
SAMPLES_DIR = os.path.join(HERE, "samples")
RESULTS_DIR = os.path.join(HERE, "results")
TASKS_PATH = os.path.join(TASKS_DIR, "tasks.json")
PREFS_PATH = os.path.join(TASKS_DIR, "preferences.json")
MANIFEST_PATH = os.path.join(SAMPLES_DIR, "manifest.json")
JUDGMENTS = {
    "glassmorphism": os.path.join(SAMPLES_DIR, "trend_glassmorphism.json"),
    "over_adoption": os.path.join(SAMPLES_DIR, "trend_over_adoption.json"),
}
DEFAULT_NOW = "2026-12-24T12:00:00Z"
DEFAULT_SEED = 20261224


def load_tasks(path=None):
    doc = protocol.load_json(path or TASKS_PATH)
    if doc.get("schema") != "harness.taste.creation.tasks/v1":
        raise protocol.CreationError("invalid_tasks", "not a task set: %r" % (doc.get("schema"),))
    return doc


def load_judgments():
    out = {}
    for name, path in sorted(JUDGMENTS.items()):
        out[name] = protocol.load_json(path)
    return out


def check_manifest(manifest_path=None, base_dir=None):
    """Verify every frozen input listed in samples/manifest.json against its sha256.

    Returns {"ok": bool, "problems": [...], "files": [...]}. A mismatch refuses the run.
    """
    manifest_path = manifest_path or MANIFEST_PATH
    base = base_dir or HERE
    manifest = protocol.load_json(manifest_path)
    problems = []
    files = []
    for entry in manifest.get("files", []):
        path = os.path.join(base, entry["path"])
        if not os.path.isfile(path):
            problems.append("missing frozen input: %s" % entry["path"])
            continue
        actual = protocol.file_sha256(path)
        files.append({"path": entry["path"], "sha256": actual, "matches": actual == entry["sha256"]})
        if actual != entry["sha256"]:
            problems.append("sha256 mismatch for %s: recorded %s != actual %s" % (entry["path"], entry["sha256"], actual))
    return {"ok": not problems, "problems": problems, "files": files, "manifest_sha256": protocol.file_sha256(manifest_path)}


def _judgment_for(task, judgments, now):
    """Pick the trend judgment for a task; refuses a judgment assessed after `now` (lookahead)."""
    name = task.get("trend_judgment")
    judgment = judgments.get(name) if name else None
    if judgment is not None and judgment.get("assessed_at"):
        brief_mod._judgment_state(judgment, now)  # raises lookahead_refused when assessed_at > now
    return judgment


def build_briefs(task_doc, judgments, now, profile_fixture=None):
    """Build plain, trend and no_profile briefs for every task. Returns {task_id: {mode: brief}}."""
    profile_fixture = profile_fixture or preferences_mod.load_fixture()
    # One T08 store (shared per process; the fixture is frozen and read-only): the profile is read
    # per task (task constraints match by task_id); unauthorized tasks take the no-profile path
    # without reading the store at all.
    reader = preferences_mod.shared_reader(profile_fixture)
    out = {}
    for task in task_doc["tasks"]:
        judgment = _judgment_for(task, judgments, now)
        authorized = task.get("profile_authorized", True) is not False
        if authorized:
            report = reader.brief(now, authorized=True, task_id=task["id"])
            pref_view = preferences_mod.select_preferences(report, authorized=True)
        else:
            pref_view = preferences_mod.select_preferences(None, authorized=False)
        info = playbook_mod.select_playbook(task)
        plain = brief_mod.build_brief(task, None, pref_view, None, "plain", now=now, playbook_info=info)
        trend = brief_mod.build_brief(task, judgment, pref_view, None, "trend", now=now, playbook_info=info)
        no_profile = brief_mod.build_brief(task, None, pref_view, None, "no_profile", now=now, playbook_info=info)
        out[task["id"]] = {"plain": plain, "trend": trend, "no_profile": no_profile}
    return out


def run_creation(now=DEFAULT_NOW, seed=DEFAULT_SEED, judge_name="creation_stub_judge", critic_name="helpful",
                 noise=None, protocol_doc=None, tasks_path=None, manifest_path=None):
    """Run briefs -> equal-budget comparison -> decision. Returns the full result dict."""
    protocol_doc = protocol_doc or protocol.load_protocol()
    check = check_manifest(manifest_path)
    if not check["ok"]:
        raise protocol.CreationError("input_manifest_mismatch", "; ".join(check["problems"]))
    task_doc = load_tasks(tasks_path)
    judgments = load_judgments()
    briefs = build_briefs(task_doc, judgments, now)
    plain_briefs = {task_id: modes["plain"] for task_id, modes in briefs.items()}
    trend_briefs = {task_id: modes["trend"] for task_id, modes in briefs.items()}
    judge_fn = judge_mod.stub_judge(seed=seed, noise=noise)
    judge_meta = judge_mod.judge_info(seed=seed, noise=noise)
    judge_meta["judge"] = judge_name
    result = compare_mod.run_comparison(
        task_doc["tasks"], plain_briefs, trend_briefs, judge_fn,
        protocol_doc["budget"], seed, protocol_doc=protocol_doc, critic_name=critic_name,
        judge_meta=judge_meta, now=now,
    )
    decision = decide_mod.decide_injection(result, protocol_doc)
    return {
        "schema": "harness.taste.creation.run/v1",
        "now": now,
        "seed": seed,
        "protocol_sha256": protocol_doc["protocol_sha256"],
        "manifest": check,
        "tasks": task_doc,
        "briefs": briefs,
        "comparison": result,
        "decision": decision,
    }


def _write_json(path, obj):
    directory = os.path.dirname(os.path.abspath(path))
    os.makedirs(directory, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n")


def _brief_summary(brief):
    """Compact summary of one brief (the full brief is reproducible with `create.py brief --json`).

    The full brief repeats the playbook rules and trend cells per task and mode; shipping that
    verbatim would bloat the repository with duplicated text, so the frozen summary keeps the
    decisions and counts and points at the command that prints the full brief.
    """
    trend = brief.get("trend_context") or {}
    return {
        "task_id": brief["task_id"],
        "mode": brief["mode"],
        "requested_mode": brief["requested_mode"],
        "important": brief["important"],
        "importance_reason": brief["importance_reason"],
        "explicit_requirements": list(brief["explicit_requirements"]),
        "constraints": {k: v for k, v in (brief.get("constraints") or {}).items() if k != "sources"},
        "constraint_conflict": brief["constraint_conflict"],
        "profile": dict(brief["profile"]),
        "preferences": [{"id": p.get("id"), "subject": p.get("subject"), "kind": p.get("kind"),
                         "polarity": p.get("polarity"), "soft": p.get("soft")} for p in brief.get("preferences") or []],
        "playbook": {"name": brief["playbook"]["name"], "fallback": brief["playbook"]["fallback"],
                     "fallback_reason": brief["playbook"]["fallback_reason"],
                     "matched_on": brief["playbook"]["matched_on"],
                     "rule_ids": brief["playbook"]["rule_ids"]},
        "variants": [{"name": v["name"], "zh": v.get("zh"), "surface_intent": v.get("surface_intent"),
                      "trend_cue": v.get("trend_cue")} for v in brief.get("variants") or []],
        "dropped_variants": [{"name": d.get("name"), "rule": d.get("rule"),
                              "violates_explicit_requirement": d.get("violates_explicit_requirement"),
                              "source": d.get("source")} for d in brief.get("dropped_variants") or []],
        "variants_status": brief["variants_status"],
        "trend_context": {"injected": trend.get("injected"), "label": trend.get("label"),
                          "label_zh": trend.get("label_zh"), "stage": trend.get("stage"),
                          "growth_call": trend.get("growth_call"), "fatigue_risk": trend.get("fatigue_risk"),
                          "fatigue_calibrated_verdict": trend.get("fatigue_calibrated_verdict"),
                          "stale": trend.get("stale"), "unknown": trend.get("unknown"),
                          "reason": trend.get("reason"), "cell_count": len(trend.get("cells") or []),
                          "caveat_count": len(trend.get("caveats") or []),
                          "judgment_digest": trend.get("judgment_digest")},
    }


def write_results(run, results_dir=None):
    directory = results_dir or RESULTS_DIR
    os.makedirs(directory, exist_ok=True)
    _write_json(os.path.join(directory, "briefs.json"), {
        "schema": "harness.taste.creation.briefs/v1",
        "synthetic": True,
        "now": run["now"],
        "protocol_sha256": run["protocol_sha256"],
        "note": "compact frozen summary of every brief; the full brief (playbook rules, trend cells and caveats) is printed by `python3 -B experiments/taste/creation/create.py brief --task <id> --mode <plain|trend|no_profile> --json`",
        "tasks": {task_id: {mode: _brief_summary(brief) for mode, brief in modes.items()}
                  for task_id, modes in run["briefs"].items()},
    })
    _write_json(os.path.join(directory, "comparison.json"), run["comparison"])
    _write_json(os.path.join(directory, "decision.json"), run["decision"])
    summary = {
        "schema": "harness.taste.creation.summary/v1",
        "synthetic": True,
        "simulated": True,
        "now": run["now"],
        "seed": run["seed"],
        "protocol_sha256": run["protocol_sha256"],
        "input_manifest_sha256": run["manifest"]["manifest_sha256"],
        "result_digest": run["comparison"]["result_digest"],
        "decision": run["decision"]["decision"],
        "mmi_outcome": run["comparison"]["mmi"]["outcome"],
        "plain_win_rate": run["comparison"]["arms"]["plain"]["blind_win_rate"]["value"],
        "trend_win_rate": run["comparison"]["arms"]["trend"]["blind_win_rate"]["value"],
        "absolute_margin": run["comparison"]["mmi"]["absolute_margin"],
        "relative_change_pct": run["comparison"]["mmi"]["relative_change_pct"],
        "plain_adherence": run["comparison"]["arms"]["plain"]["constraint_adherence"]["value"],
        "trend_adherence": run["comparison"]["arms"]["trend"]["constraint_adherence"]["value"],
        "plain_improvement_rate": run["comparison"]["arms"]["plain"]["improvement"]["improvement_rate"]["value"],
        "trend_improvement_rate": run["comparison"]["arms"]["trend"]["improvement"]["improvement_rate"]["value"],
        "judge_blind": run["comparison"]["blind_check"]["blind"],
        "tasks": len(run["comparison"]["tasks"]),
        "decision_reasons": [r["rule"] for r in run["decision"]["reasons"]],
    }
    _write_json(os.path.join(directory, "summary.json"), summary)
    return summary


def summary_line(run):
    """The one assertable last line printed by the CLI and replay.sh."""
    comparison = run["comparison"]
    decision = run["decision"]
    arms = comparison["arms"]
    return "taste-creation-ok tasks=%d plain_win_rate=%.4f trend_win_rate=%.4f mmi=%s decision=%s judge_blind=%s" % (
        len(comparison["tasks"]),
        arms["plain"]["blind_win_rate"]["value"],
        arms["trend"]["blind_win_rate"]["value"],
        comparison["mmi"]["outcome"],
        decision["decision"],
        str(comparison["blind_check"]["blind"]).lower(),
    )
