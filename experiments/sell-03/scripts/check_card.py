#!/usr/bin/env python3
"""Smallest useful check for a SELL problem card directory (issue #34).

Checks, with no dependencies beyond the Python standard library:
  1. problem-card.md exists and names every required field heading (Chinese or English key).
  2. problem-card.json parses and has the required top-level keys, all non-empty;
     single-source status is marked (status says single-source / unverified).
  3. measurement-requirements.md names the four required metrics (#18).
  4. evidence-log.md exists and cites at least one public URL and the repo issue.
  5. No machine-specific absolute home path (a leading /Users/<name>/ or /home/<name>/)
     appears in any shipped file under the directory; URLs are allowed.

Usage: python3 experiments/sell-03/scripts/check_card.py experiments/sell-03
Exit 0 when every check passes; 1 otherwise, listing what failed.
"""
import json
import re
import sys
from pathlib import Path

REQUIRED_JSON_KEYS = [
    "id", "version", "issue", "source", "user", "budget_decider", "trigger_scenario",
    "current_alternatives", "loss", "counter_evidence", "unknowns",
    "team_size_comparison", "region_language", "decision_rules", "measurement_requirements_ref",
]
REQUIRED_MD_PHRASES = [
    "来源", "使用者", "预算决策者", "触发场景", "替代做法", "损失", "反证", "未知项",
    "另一种团队规模", "地区与语言", "继续", "改题", "停止",
]
REQUIRED_METRICS = [
    "每次合格交付的等待分钟", "重跑次数", "人工分钟", "误用验证结果次数",
]
HOME_PATH = re.compile(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/")


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: check_card.py <card-dir>")
        return 2
    root = Path(sys.argv[1])
    problems = []

    md = root / "problem-card.md"
    if not md.is_file():
        problems.append(f"missing {md}")
    else:
        text = md.read_text(encoding="utf-8")
        for phrase in REQUIRED_MD_PHRASES:
            if phrase not in text:
                problems.append(f"problem-card.md: missing required phrase {phrase!r}")
        if "待验证" not in text:
            problems.append("problem-card.md: single-source status '待验证' is not stated")

    js = root / "problem-card.json"
    if not js.is_file():
        problems.append(f"missing {js}")
    else:
        try:
            card = json.loads(js.read_text(encoding="utf-8"))
        except json.JSONDecodeError as error:
            problems.append(f"problem-card.json: invalid JSON: {error}")
            card = None
        if isinstance(card, dict):
            for key in REQUIRED_JSON_KEYS:
                value = card.get(key)
                if value in (None, "", [], {}):
                    problems.append(f"problem-card.json: required key {key!r} is missing or empty")
            if card.get("schema") != "harness.sell.problem-card/v1":
                problems.append("problem-card.json: schema is not harness.sell.problem-card/v1")
            status = str(card.get("status", ""))
            if "single_source" not in status and "unverified" not in status:
                problems.append("problem-card.json: status does not mark single-source/unverified")
            loss = card.get("loss", {})
            for metric in ("waiting_minutes_per_qualified_delivery", "rerun_count",
                           "human_minutes", "misused_verification_results"):
                if metric not in loss:
                    problems.append(f"problem-card.json: loss.{metric} is missing")
            rules = card.get("decision_rules", {})
            for key in ("continue", "change_question", "stop"):
                if not rules.get(key):
                    problems.append(f"problem-card.json: decision_rules.{key} is missing or empty")
        elif card is not None:
            problems.append("problem-card.json: top level is not an object")

    req = root / "measurement-requirements.md"
    if not req.is_file():
        problems.append(f"missing {req}")
    else:
        text = req.read_text(encoding="utf-8")
        for metric in REQUIRED_METRICS:
            if metric not in text:
                problems.append(f"measurement-requirements.md: missing metric {metric!r}")

    log = root / "evidence-log.md"
    if not log.is_file():
        problems.append(f"missing {log}")
    else:
        text = log.read_text(encoding="utf-8")
        if "https://github.com/" not in text:
            problems.append("evidence-log.md: no public GitHub URL cited")
        if "#9" not in text or "#18" not in text:
            problems.append("evidence-log.md: repo issues #9 and #18 are not both cited")
        if "待验证" not in text:
            problems.append("evidence-log.md: single-source label '待验证' is not stated")

    for path in sorted(root.rglob("*")):
        if path.is_file():
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            for found in HOME_PATH.finditer(text):
                line = text[:found.start()].count("\n") + 1
                problems.append(f"{path}:{line}: machine-specific home path: {found.group(0)}")

    if problems:
        print(f"FAIL ({len(problems)} problem(s)):")
        for problem in problems:
            print(f"  - {problem}")
        return 1
    print(f"PASS: {root} (required fields, 4 metrics, decision rules, single-source label, no home paths)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
