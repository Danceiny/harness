"""Routing work to the cheapest model that can do it well.

Two tiers. The **flagship** thinks: architecture, planning, review, the bug that
resisted two attempts. The **flash** tier does: most code, tests, mechanical
edits, running things. Roles map to tiers; tiers map to an agent tool and a
model; runners know how to start that tool headless. All of it is configuration
(``engineer.toml``), so the same engineer runs on any model and any agent CLI.

``delegate`` hands one bounded work order to another model. ``drive`` is the
outer loop: it keeps a headless agent on a task until the task is closed — the
way to get "keeps going until done" from tools that have no stop hook.
"""
from __future__ import annotations

import os
import shutil

from . import clock, config, evidence, handoff, journal, notify, tasks, util

OWN_MARK = "[harness]"

ROLE_BRIEFS = {
    "architect": "Design only: boundaries, dependencies, trade-offs, and one decision with its reason. Write no code.",
    "planner": "Turn the goal into ordered, independently verifiable steps with an acceptance check each. Write no code.",
    "reviewer": "Review independently. Read the diff and the acceptance, not the author's story. "
                "Verdict ACCEPT or REWORK, findings ranked, each with file and line.",
    "debugger": "Find the root cause: reproduce, build the timeline, test one hypothesis at a time. "
                "Fix only once the cause is proven.",
    "coder": "Implement exactly what the order says, in the style of the surrounding code. Run the narrowest check that proves it.",
    "tester": "Write or run the tests the order names. Report raw outcomes; do not fix product code unless told to.",
    "runner": "Run the commands and report raw outcomes with evidence ids. Change nothing.",
    "scribe": "Write or update the documents the order names. Facts from the code and the evidence only.",
}


def tiers() -> dict:
    return config.load_engineer()["tiers"]


def roles() -> dict:
    return config.load_engineer()["roles"]


def resolve(name: str) -> dict:
    """A role or a tier name to {role, tier, agent, model}."""
    name = (name or "coder").strip().lower()
    all_tiers, all_roles = tiers(), roles()
    if name in all_tiers:
        role, tier = "", name
    elif name in all_roles:
        role, tier = name, str(all_roles[name])
    else:
        raise util.HarnessError("unknown role or tier %r (roles: %s; tiers: %s)" % (
            name, ", ".join(sorted(all_roles)), ", ".join(sorted(all_tiers))))
    if tier not in all_tiers:
        raise util.HarnessError("role %s points at tier %r, which engineer.toml does not define" % (role, tier))
    spec = all_tiers[tier]
    return {"role": role, "tier": tier, "agent": str(spec.get("agent") or "claude"), "model": str(spec.get("model") or "")}


def runner_argv(agent: str, model: str, prompt: str) -> list:
    runners = config.load_engineer()["runners"]
    spec = runners.get(agent)
    if not spec or not spec.get("command"):
        raise util.HarnessError(
            "no runner for agent %r: add [runners.%s] command = [...] to engineer.toml "
            "(placeholders: {prompt}, {model})" % (agent, agent))
    argv = []
    for part in list(spec["command"]) + list(spec.get("extra") or []):
        part = str(part)
        if "{model}" in part and not model:
            raise util.HarnessError("the tier has no model, but the %s runner needs one" % agent)
        argv.append(part.replace("{prompt}", prompt).replace("{model}", model))
    if not any(prompt in part for part in argv):
        raise util.HarnessError("the %s runner command has no {prompt} placeholder" % agent)
    return argv


def runner_available(agent: str) -> bool:
    spec = config.load_engineer()["runners"].get(agent) or {}
    command = spec.get("command") or []
    return bool(command) and shutil.which(str(command[0])) is not None


# --- prompts ---------------------------------------------------------------------------

def work_order(project, task: dict, target: dict, instruction: str) -> str:
    """One bounded piece of work for another model, with everything it needs and nothing else."""
    role = target["role"] or "coder"
    state = clock.status(task)
    lines = [
        "%s WORK ORDER — role: %s (%s tier) — task %s" % (OWN_MARK, role, target["tier"], task["id"]),
        "You are doing one bounded piece of a larger task for another engineer session. "
        "Do exactly this; do not widen the scope.",
        "",
        "## Role",
        ROLE_BRIEFS.get(role, ROLE_BRIEFS["coder"]),
        "",
        "## Task",
        "%s%s" % (task["title"], (" — " + task["goal"]) if task.get("goal") else ""),
        "",
        "## Do",
        instruction.strip(),
        "",
        "## Context",
        "- Read first: %s" % project.relative(handoff.path_for(project, task)),
        "- Time: %s" % clock.line(task),
    ]
    if task.get("dod"):
        lines.append("- Acceptance of the whole task (yours is only the part above):")
        lines += ["  - %s %s" % (item["id"], item["text"]) for item in task["dod"]]
    lines += [
        "",
        "## Rules",
        "- Workspace-relative paths only. Stay inside the files the order implies.",
        "- Do not commit, push or close the task unless the order says so.",
        "- Anything that cannot be undone (money, messages to people, deleting data, exposing data, publishing): "
        "stop and say so.",
        "- Run what counts through `harness prove -- <command>` and cite the evidence id.",
        "",
        "## Reply in exactly this shape",
        "RESULT: done | partial | blocked",
        "CHANGED: <files, workspace-relative>",
        "EVIDENCE: <evidence ids, or commands with their outcome>",
        "OPEN: <what is left, or what blocked you; `none` if nothing>",
    ]
    if state["mode"] in ("blitz", "overdue"):
        lines.insert(2, "Time is short: %s." % clock.due_phrase(state))
    return "\n".join(lines)


def continue_prompt(project, task: dict, results: list, iteration: int, limit: int) -> str:
    """What the driver says to a headless engineer session on each turn."""
    gaps = tasks.gaps(results)
    lines = [
        "%s Continue task %s — %s (pass %d of %d)." % (OWN_MARK, task["id"], task["title"], iteration, limit),
        "Start with `harness brief`, then read %s." % project.relative(handoff.path_for(project, task)),
        "Time: %s." % clock.line(task),
        "",
        "Definition of Done still open:",
    ]
    for gap in gaps:
        lines.append("- %s %s — %s" % (gap["id"], gap["text"], util.one_line(gap["detail"], 300)))
    lines += [
        "",
        "Work until every item passes, then run `harness done --summary \"<one line: the outcome>\"`.",
        "If only a human can unblock it: `harness task block --reason \"<fact>\" --need \"<what only they can give>\"`.",
        "Keep the handoff current as you go: `harness checkpoint -m \"<state · decision · next>\"`.",
    ]
    return "\n".join(lines)


# --- running -----------------------------------------------------------------------------

def _child_env(extra: dict) -> dict:
    env = dict(os.environ)
    env.update(extra)
    return env


def delegate(project, task: dict, role: str, instruction: str, dry_run: bool = False,
             timeout_minutes: float | None = None, echo: bool = False) -> dict:
    """Run one work order on the tier the role maps to. Returns the evidence record."""
    target = resolve(role)
    prompt = work_order(project, task, target, instruction)
    argv = runner_argv(target["agent"], target["model"], prompt)
    if dry_run:
        return {"dry_run": True, "target": target, "argv": argv, "prompt": prompt}
    os.environ.update({"HARNESS_DELEGATED": "1", "HARNESS_ROLE": target["role"] or target["tier"]})
    try:
        meta = evidence.run_recorded(
            project, argv, label="delegate-%s" % (target["role"] or target["tier"]), task_id=task["id"],
            timeout=(timeout_minutes * 60) if timeout_minutes else None, stream=echo)
    finally:
        os.environ.pop("HARNESS_DELEGATED", None)
        os.environ.pop("HARNESS_ROLE", None)
    journal.log("delegate", project=project, task=task["id"], role=target["role"], tier=target["tier"],
                agent=target["agent"], model=target["model"], evidence=meta["id"], exit_code=meta["exit_code"],
                duration_s=meta["duration_s"])
    meta["target"] = target
    return meta


def drive(project, task: dict, role: str = "coder", max_iterations: int | None = None,
          time_limit: str = "", echo: bool = False, say=print) -> dict:
    """Keep a headless agent on the task until it is closed, blocked, or the budget runs out."""
    cfg = config.load_engineer()["run"]
    limit = int(max_iterations or cfg.get("max_iterations") or 6)
    budget = util.parse_duration(time_limit or str(cfg.get("time_limit") or "2h"))
    target = resolve(role)
    started = util.now()
    outcome = {"state": task["state"], "iterations": 0, "evidence": [], "reason": ""}
    if task["state"] in ("queued", "paused", "stalled"):
        tasks.focus(project, task)
    for iteration in range(1, limit + 1):
        task = tasks.load(project, task["id"])
        if task["state"] in ("done", "cancelled", "blocked"):
            outcome["reason"] = "task is %s" % task["state"]
            break
        if util.now() - started > budget:
            outcome["reason"] = "time limit %s reached" % util.human_delta(budget)
            break
        results = tasks.evaluate(project, task, run=True)
        prompt = continue_prompt(project, task, results, iteration, limit)
        argv = runner_argv(target["agent"], target["model"], prompt)
        say("pass %d/%d — %s on %s/%s — open: %s" % (
            iteration, limit, task["id"], target["agent"], target["model"] or "default",
            ", ".join(gap["id"] for gap in tasks.gaps(results)) or "none"))
        os.environ["HARNESS_DRIVEN"] = "1"
        try:
            meta = evidence.run_recorded(project, argv, label="drive-%d" % iteration, task_id=task["id"],
                                         timeout=max(60.0, (budget - (util.now() - started)).total_seconds()),
                                         stream=echo)
        finally:
            os.environ.pop("HARNESS_DRIVEN", None)
        outcome["iterations"] = iteration
        outcome["evidence"].append(meta["id"])
        journal.log("drive.pass", project=project, task=task["id"], iteration=iteration, tier=target["tier"],
                    agent=target["agent"], model=target["model"], evidence=meta["id"], exit_code=meta["exit_code"])
        if meta["exit_code"] == 127:
            outcome["reason"] = "the %s runner did not start (see evidence %s)" % (target["agent"], meta["id"])
            break
    else:
        outcome["reason"] = "%d passes used" % limit
    task = tasks.load(project, task["id"])
    outcome["state"] = task["state"]
    if task["state"] == "active":
        tasks.set_state(project, task, "stalled", "harness drive stopped: %s" % outcome["reason"])
        outcome["state"] = "stalled"
        notify.send("stalled", "Task stalled: %s" % task["title"],
                    "harness drive stopped after %d passes: %s.\nOpen it: harness task show %s"
                    % (outcome["iterations"], outcome["reason"], task["id"]),
                    project=project, task=task["id"], urgent=True)
    return outcome
