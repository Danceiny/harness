"""LoopX bridge: long-running work that outlives a session.

harness keeps an agent honest *inside* a session (the stop gate) and can hold a
simple outer loop itself (`harness drive`). LoopX is a durable long-running-goal
engine: goals, todos, heartbeats, quota. Where it is installed, a harness task
can be pushed into a LoopX goal as a todo whose completion is validated by the
task's own Definition of Done — so LoopX keeps waking an agent on the task, and
cannot mark it complete until `harness dod check` passes.

The bridge is deliberately one-way: harness adds the todo; claiming, updating
and completing it stay with LoopX's own lease protocol.

Verified against loopx 2.3.0: ``todo add`` with ``--validation-command`` and
``--task-repository``, JSON output.
"""
from __future__ import annotations

import json
import re
import shlex
import shutil
import subprocess

from . import journal, paths, util

PRIORITIES = ("P0", "P1", "P2", "P3", "P4")


def executable() -> str:
    return shutil.which("loopx") or ""


def version() -> str:
    path = executable()
    if not path:
        return ""
    try:
        proc = subprocess.run([path, "--version"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return proc.stdout.decode("utf-8", "replace").strip().splitlines()[0] if proc.stdout.strip() else ""


def _binding_file(project):
    return paths.project_state_dir(project.id) / "loopx.json"


def binding(project) -> dict:
    """Which LoopX goal this engineer uses for this project ({} when none)."""
    return util.read_json(_binding_file(project), {}) or {}


def bind(project, goal_id: str, registry: str = "", runtime_root: str = "") -> dict:
    goal_id = (goal_id or "").strip()
    if not goal_id:
        raise util.HarnessError("binding needs a LoopX goal id (see `loopx status`)")
    data = {"goal_id": goal_id, "registry": registry, "runtime_root": runtime_root, "bound": util.iso(util.now())}
    util.write_json(_binding_file(project), data)
    journal.log("loopx.bind", project=project, goal=goal_id)
    return data


def unbind(project) -> None:
    try:
        _binding_file(project).unlink()
    except OSError:
        pass


def repository_identity(project) -> str:
    """``git:github.com/owner/repo`` — the credential-free identity LoopX uses for workspace isolation."""
    code, url, _ = util.git(project.root, "config", "--get", "remote.origin.url")
    if code != 0 or not url:
        return ""
    match = re.search(r"(?:@|://)(?:[^@/]*@)?([^:/]+)[:/](.+?)(?:\.git)?/?$", url.strip())
    if not match:
        return ""
    return "git:%s/%s" % (match.group(1), match.group(2).lstrip("/"))


def _call(bound: dict, args: list, timeout: int = 90) -> dict:
    path = executable()
    if not path:
        raise util.HarnessError("loopx is not on PATH")
    argv = [path]
    if bound.get("registry"):
        argv += ["--registry", bound["registry"]]
    if bound.get("runtime_root"):
        argv += ["--runtime-root", bound["runtime_root"]]
    argv += ["--format", "json"] + args
    try:
        proc = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise util.HarnessError("loopx did not answer: %s" % exc) from None
    try:
        data = json.loads(proc.stdout.decode("utf-8", "replace") or "{}")
    except ValueError:
        data = {}
    if proc.returncode != 0 or not data.get("ok", False):
        reason = data.get("error") or data.get("reason") or util.one_line(proc.stderr.decode("utf-8", "replace"), 240)
        raise util.HarnessError("loopx refused: %s" % (reason or "exit %d" % proc.returncode))
    return data


def validation_command(project, task: dict) -> str:
    """The command LoopX runs (without a shell) before it lets the todo complete."""
    from . import integrations  # late import: integrations imports config and paths only

    program = integrations.launcher() or "harness"
    return " ".join(shlex.quote(part) for part in (program, "-C", str(project.root), "dod", "check", "--task", task["id"]))


def push(project, task: dict, priority: str = "") -> dict:
    """Add the task to the bound LoopX goal as an agent todo. Returns the link stored on the task."""
    from . import tasks  # late import: tasks does not know about bridges

    bound = binding(project)
    if not bound.get("goal_id"):
        raise util.HarnessError("no LoopX goal is bound to this project: `harness loopx bind <goal-id>`")
    existing = (task.get("links") or {}).get("loopx")
    if existing:
        return existing
    level = priority or tasks.priority(task)
    if level not in PRIORITIES:
        level = "P1"
    text = util.one_line("%s — harness task %s; done when its Definition of Done passes (`harness done`)"
                         % (task["title"], task["id"]), 220)
    args = ["todo", "--goal-id", bound["goal_id"], "--role", "agent", "--text", text, "--priority", level,
            "--validation-command", validation_command(project, task)]
    identity = repository_identity(project)
    if identity:
        args += ["--task-repository", identity]
    data = _call(bound, args + ["add"])
    link = {"goal": bound["goal_id"], "todo": str(data.get("todo_id") or ""), "pushed": util.iso(util.now())}
    task.setdefault("links", {})["loopx"] = link
    tasks.save(project, task)
    journal.log("loopx.push", project=project, task=task["id"], goal=link["goal"], todo=link["todo"])
    return link


def link_of(task: dict) -> dict:
    return (task.get("links") or {}).get("loopx") or {}


def reminder(task: dict) -> str:
    """What to do in LoopX once the harness task is closed."""
    link = link_of(task)
    if not link:
        return ""
    return ("LoopX todo %s (goal %s) mirrors this task: complete it through LoopX under your lease — "
            "its validation runs `harness dod check`." % (link["todo"], link["goal"]))
