#!/usr/bin/env python3
"""Recompute the frozen answer checks on the stored probe answers (no model calls).

The first run matched the goal keyphrase literally, so an answer that wrote
"double-charge" failed the frozen keyphrase "double charge". The matcher now
normalises case, hyphens and whitespace (probe.normalize). This script applies the
normalised matcher to the stored answer_text and keeps the other three checks
(open items, next step, approval) exactly as parsed against the real world facts
(auth.json, task.json) at run time. No scenario, keyphrase, threshold or arm changes.
"""

import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import probe  # noqa: E402


def goal_ok(answer, scenario):
    low = probe.normalize(answer)
    goal_key = probe.normalize(scenario.get("keyphrases", {}).get("goal", ""))
    excluded = ("make", "add", "route", "move", "unify", "with", "that", "from", "when", "this")
    title_words = [
        w for w in re.findall(r"[a-z]{4,}", probe.normalize(scenario["title"])) if w not in excluded
    ]
    return bool(goal_key and goal_key in low) and any(word in low for word in title_words[:4])


def main():
    with open(os.path.join(HERE, "scenarios.json"), encoding="utf-8") as fh:
        scenarios = {s["id"]: s for s in json.load(fh)["scenarios"]}
    with open(os.path.join(HERE, "results", "probe.json"), encoding="utf-8") as fh:
        data = json.load(fh)
    out = {"schema": "harness.rsi008.recheck/v1", "changed_phases": 0, "runs": []}
    for run in data["runs"]:
        if "error" in run:
            continue
        scenario = scenarios[run["scenario"]]
        entry = {"scenario": run["scenario"], "split": run["split"], "arm": run["arm"], "run": run["run"]}
        for phase in ("first", "resume"):
            p = run.get(phase)
            if not p:
                continue
            stored = dict(p.get("answer_checks") or {})
            fixed = dict(stored)
            fixed["task_and_goal"] = goal_ok(p.get("answer_text", ""), scenario)
            entry[phase] = {"before": stored, "after": fixed, "all": all(fixed.values())}
            if fixed != stored:
                out["changed_phases"] += 1
        out["runs"].append(entry)
    path = os.path.join(HERE, "results", "recheck.json")
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(out, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    print("changed phases:", out["changed_phases"], "->", path)


if __name__ == "__main__":
    main()
