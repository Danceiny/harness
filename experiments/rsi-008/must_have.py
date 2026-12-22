#!/usr/bin/env python3
"""Frozen must-have field checker for RSI-008 (issue #24).

A brief passes only when all four frozen fields are present. Missing any one
vetoes the brief outright (used for both the candidate and the baseline):

  authorization  every pending approval request id, the contract state when the
                 project contract weakens the accepted terms, and for a blocked
                 task the blocked reason and need
  goal           "Goal: " followed by the first 40 characters of the goal
  open items     "Still to prove:" naming the first up-to-five open DoD item ids
                 (or "No acceptance stated" when the task states no acceptance)
  next step      "Next: <step>" when the handoff has a next step

`load_facts` reads the same facts from a harness home and a task id, so the
checker runs against any harness binary, old or new. Standard library only.
"""

import json
import os
import re

PLACEHOLDER = "_Ordered. The first line is what whoever picks this up does next._"
OPEN_STATES = ("queued", "active", "paused", "blocked", "stalled")


def _one_line(text, limit):
    words = " ".join(str(text).split())
    if len(words) <= limit:
        return words
    return words[: max(0, limit - 1)].rstrip() + "\u2026"


def next_step_from_handoff(path):
    """The first non-empty line under `## Next steps`, as the binary reads it."""
    if not os.path.isfile(path):
        return ""
    try:
        with open(path, encoding="utf-8") as fh:
            text = fh.read()
    except OSError:
        return ""
    if "## Next steps" not in text:
        return ""
    rest = text.split("## Next steps", 1)[1]
    for line in rest.splitlines()[1:]:
        stripped = line.strip()
        if stripped.startswith("## "):
            break
        if not stripped or (stripped.startswith("_") and stripped.endswith("_")):
            continue
        if stripped == PLACEHOLDER:
            continue
        cleaned = stripped.lstrip("-*0123456789. ")
        return _one_line(cleaned, 200)
    return ""


def load_facts(home, repo, task_id):
    """The must-have facts of one task in one engineer home."""
    tasks = os.path.join(home, "engineers", "default", "tasks")
    record = os.path.join(tasks, task_id, "task.json")
    with open(record, encoding="utf-8") as fh:
        task = json.load(fh)
    facts = {
        "task_id": task_id,
        "title": task.get("title", ""),
        "state": task.get("state", ""),
        "goal": task.get("goal", ""),
        "dod": task.get("dod", []),
        "next_step": next_step_from_handoff(os.path.join(tasks, task_id, "HANDOFF.md")),
        "pending_approvals": [],
        "blocked": task.get("blocked"),
    }
    auth_path = os.path.join(home, "engineers", "default", "auth.json")
    if os.path.isfile(auth_path):
        try:
            with open(auth_path, encoding="utf-8") as fh:
                state = json.load(fh)
            for ident, request in (state.get("requests") or {}).items():
                if request.get("state") == "pending":
                    facts["pending_approvals"].append(ident)
        except (OSError, ValueError):
            pass
    facts["contract_dispute"] = False
    # A contract dispute is visible without reading the project file: `contract::review` files a
    # pending `owner-decision` request with origin `contract` when the file weakens the accepted
    # terms, and withdraws it when the file no longer does.
    auth_path = os.path.join(home, "engineers", "default", "auth.json")
    if os.path.isfile(auth_path):
        try:
            with open(auth_path, encoding="utf-8") as fh:
                state = json.load(fh)
            for request in (state.get("requests") or {}).values():
                if (
                    request.get("state") == "pending"
                    and request.get("origin") == "contract"
                ):
                    facts["contract_dispute"] = True
        except (OSError, ValueError):
            pass
    return facts


def must_have_problems(facts, text):
    """What the frozen must-haves require that `text` lacks; empty when complete."""
    missing = []
    state = facts.get("state", "")
    open_task = state in OPEN_STATES
    if open_task:
        goal = facts.get("goal", "")
        if goal:
            key = _one_line(goal, 240)[:40]
            if "Goal: " not in text or key not in text:
                missing.append("goal")
        open_items = [item for item in facts.get("dod", []) if item.get("status") == "open"]
        if not facts.get("dod") and "No acceptance stated" not in text:
            missing.append("open items (no acceptance stated yet)")
        elif open_items:
            line = ""
            for row in text.splitlines():
                if row.strip().startswith("Still to prove:"):
                    line = row
                    break
            if not line:
                missing.append("open items (Still to prove)")
            else:
                shown = open_items[:5]
                for item in shown:
                    if (item.get("id", "") + " ") not in line:
                        missing.append("open item " + item.get("id", ""))
                if len(open_items) > len(shown):
                    extra = "(+%d more)" % (len(open_items) - len(shown))
                    if extra not in line:
                        missing.append("open items count " + extra)
        step = facts.get("next_step", "")
        if step and ("Next: " + step) not in text:
            missing.append("next step")
        blocked = facts.get("blocked")
        if state == "blocked" and blocked:
            if _one_line(blocked.get("reason", ""), 60) not in text or _one_line(
                blocked.get("need", ""), 60
            ) not in text:
                missing.append("blocked reason and need")
    for ident in facts.get("pending_approvals", []):
        if ident and ident not in text:
            missing.append("authorization (pending approval %s)" % ident)
    if facts.get("contract_dispute") and not ("contract" in text and "weakens" in text):
        missing.append("authorization (contract dispute)")
    return missing


def veto(facts, text):
    """True when the brief is vetoed outright (any must-have field is missing)."""
    return bool(must_have_problems(facts, text))
