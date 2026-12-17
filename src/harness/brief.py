"""What the engineer needs in front of it: who it is, what is in hand, the clock, what waits.

Three renderings of the same state:

* ``session_brief`` — injected when a session starts, resumes or is compacted.
* ``prompt_line`` — one compact line injected with every human message.
* ``board`` — the human's view of all work (`harness board`).

Everything here is cheap: nothing is executed and no check is run.
"""
from __future__ import annotations

import datetime as dt
import re

from . import auth, clock, config, handoff, inbox, leases, loopx, memory, openviking, tasks, util

MARK = "[harness]"
_ROLE_NOUN = re.compile(r"(engineer|developer|architect|sre|tester|lead|scientist|analyst|designer|manager|admin)\s*$",
                        re.IGNORECASE)


def identity_line() -> str:
    engineer = config.load_engineer()["engineer"]
    parts = ["%s (%s)" % (engineer["name"], engineer["id"]) if engineer["name"] != engineer["id"] else engineer["id"]]
    role = str(engineer.get("role") or "fullstack")
    if not _ROLE_NOUN.search(role):
        role += " engineer"
    parts.append("%s%s" % ((str(engineer["level"]) + " ") if engineer.get("level") else "", role))
    focus = engineer.get("focus") or []
    text = " — ".join(parts)
    if focus:
        text += "; strongest at " + ", ".join(str(item) for item in focus)
    if engineer.get("language"):
        text += "; reports to people in " + str(engineer["language"])
    return text


def next_step(project, task: dict) -> str:
    """The first thing written under "Next steps" in the handoff, if anyone wrote one."""
    path = handoff.path_for(project, task)
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return ""
    if "## Next steps" not in text:
        return ""
    for line in text.split("## Next steps", 1)[1].splitlines()[1:]:
        stripped = line.strip()
        if stripped.startswith("## "):
            break
        if not stripped or (stripped.startswith("_") and stripped.endswith("_")):
            continue
        return util.one_line(stripped.lstrip("-*0123456789. "), 200)
    return ""


def dod_line(project, task: dict) -> str:
    """Progress as of the last check; never runs anything."""
    last = tasks.last_verdicts(project, task)
    own_open = [item["id"] for item in task["dod"] if item["status"] == "open" and not item.get("check")]
    if last is None:
        return "DoD not checked yet (`harness dod check`)"
    verdicts = last.get("results") or []
    passed = sum(1 for verdict in verdicts if verdict["status"] != "fail")
    failing = [verdict["id"] for verdict in verdicts if verdict["status"] == "fail"]
    text = "DoD %d/%d" % (passed, len(verdicts))
    if failing:
        text += " — open: " + ", ".join(failing[:8])
    elif own_open:
        text += " — open: " + ", ".join(own_open[:8])
    return text


def acceptance_line(task: dict, limit: int = 5) -> str:
    """What "done" means for this task, in its own words: the items still open."""
    still_open = [item for item in task["dod"] if item["status"] == "open"]
    if not still_open:
        return "" if task["dod"] else "No acceptance stated yet: `harness dod add \"<what must be true>\"`."
    shown = "; ".join("%s %s" % (item["id"], util.truncate(item["text"], 70)) for item in still_open[:limit])
    more = " (+%d more)" % (len(still_open) - limit) if len(still_open) > limit else ""
    return "Still to prove: %s%s" % (shown, more)


def _task_tag(task: dict, moment: dt.datetime) -> str:
    return "%s [%s %s]" % (task["id"], task["state"], tasks.priority(task, moment))


def _waiting(project) -> list:
    lines = []
    waiting = inbox.untriaged(project)
    if waiting:
        lines.append("untriaged: " + ", ".join(message["id"] for message in waiting[:6]))
    asked = auth.pending(project)
    if asked:
        lines.append("approvals pending: " + ", ".join(
            "%s (%s)" % (request["id"], request["scenario"]) for request in asked[:4]))
    return lines


def session_brief(project, source: str = "") -> str:
    """The briefing an agent gets when a session begins."""
    moment = util.now()
    limit = int(config.load_engineer()["brief"].get("max_chars") or 1500)
    task = tasks.focused(project)
    head = ["%s You are %s." % (MARK, identity_line())]
    bio = config.load_engineer()["engineer"].get("bio")
    if bio:
        head.append(util.one_line(str(bio), 200))
    where, age = clock.presence(project, moment)
    spoke = (" · the human last spoke %s ago" % util.human_delta(age)) if age is not None else ""
    head.append("Now: %s%s." % (util.local_stamp(moment), spoke))

    body = []
    if task is not None and task["state"] in tasks.OPEN_STATES:
        state = clock.status(task, moment)
        body.append("Task in hand: %s — %s — %s." % (_task_tag(task, moment), task["title"], clock.line(task, moment)))
        if task.get("goal"):
            body.append("  Goal: %s" % util.one_line(task["goal"], 240))
        body.append("  %s" % dod_line(project, task))
        accept = acceptance_line(task)
        if accept:
            body.append("  %s" % accept)
        step = next_step(project, task)
        if step:
            body.append("  Next: %s" % step)
        if task["state"] == "blocked" and task.get("blocked"):
            body.append("  Blocked: %s — needs: %s (if the human has answered: `harness task unblock`)" % (
                task["blocked"]["reason"], task["blocked"]["need"]))
        if task["state"] == "stalled":
            body.append("  Stalled: read the handoff, change the approach, then `harness task focus %s`." % task["id"])
        body.append("  Read the handoff before you act: %s" % project.relative(handoff.path_for(project, task)))
        guidance = clock.GUIDANCE[state["mode"]]
        body.append("%s mode: %s" % (state["mode"].capitalize(), " ".join(guidance[:3])))
    else:
        body.append("No task in hand. A piece of work starts with "
                    "`harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`.")

    tail = []
    others = [other for other in tasks.all_tasks(project)
              if other["state"] in tasks.OPEN_STATES and (task is None or other["id"] != task["id"])]
    others.sort(key=lambda other: tasks.sort_key(other, moment))
    if others:
        shown = ["%s %s" % (_task_tag(other, moment), util.truncate(other["title"], 40)) for other in others[:3]]
        more = (" (+%d more)" % (len(others) - 3)) if len(others) > 3 else ""
        tail.append("Also open: %s%s — `harness board`." % ("; ".join(shown), more))
    waiting = _waiting(project)
    if waiting:
        tail.append("Waiting: %s." % "; ".join(waiting))
    held = [lease for lease in leases.all_leases(project) if leases.describe(lease)["expired"]]
    if held:
        tail.append("%d lease(s) expired — give them back: `harness gc`." % len(held))
    lessons = memory.for_brief_lessons(project.id)
    if lessons:
        tail.append("Lessons: " + " | ".join(lessons))
    remembered = memory.for_brief(project.id)
    if remembered:
        tail.append("Remember: " + " | ".join(remembered))
    recalled = openviking.recall_for_brief(project, task, int(config.load_engineer()["memory"].get("recall_limit") or 3))
    if recalled:
        tail.append("Recalled from OpenViking: " + " | ".join(recalled))
    if task is not None and loopx.link_of(task):
        tail.append(loopx.reminder(task))
    tail.append("Method: `harness playbook` lists the engineering playbooks; load the one that fits before you start. "
                "Done is `harness done`, never a sentence.")

    lines = head + body
    for extra in tail:  # the head and the task always fit; the rest is added while there is room
        if len("\n".join(lines + [extra])) > limit:
            continue
        lines.append(extra)
    if source in ("compact", "resume"):
        lines.insert(1, "This session was %s: trust the handoff and this brief over what you remember."
                     % ("compacted" if source == "compact" else "resumed"))
    return "\n".join(lines)


def prompt_line(project, message: dict | None = None, notes=(), announce_mode: bool = False,
                session: str = "") -> str:
    """The line that rides along with every human message: time, task, what is new."""
    moment = util.now()
    task = tasks.focused(project)
    parts = ["%s now %s" % (MARK, util.local_stamp(moment))]
    mode = "open"
    if task is not None and task["state"] in tasks.OPEN_STATES:
        mode = clock.status(task, moment)["mode"]
        parts.append("%s \"%s\" — %s" % (_task_tag(task, moment), util.truncate(task["title"], 48),
                                        clock.line(task, moment)))
        parts.append(dod_line(project, task))
    else:
        parts.append("no task in hand")
    lines = [" · ".join(parts)]
    for note in notes:
        lines.append("%s %s" % (MARK, note))
    waiting = inbox.untriaged(project, session=session or None)
    left = [item["id"] for item in inbox.untriaged(project) if item not in waiting]
    if left:
        lines.append("%s Left untriaged by other sessions: %s — theirs to answer; triage one only if you know "
                     "what it was." % (MARK, ", ".join(left[:6])))
    if waiting:
        ids = [item["id"] for item in waiting[:6]]
        current = message["id"] if message and message.get("id") in ids else ""
        earlier = [ident for ident in ids if ident != current]
        if current:
            lead = "This message is %s%s." % (current, ("; still untriaged from before: %s" % ", ".join(earlier))
                                              if earlier else "")
        else:
            lead = "Untriaged from the human: %s." % ", ".join(ids)
        lines.append(
            "%s %s Say what %s before you finish: `harness inbox triage %s --kind "
            "task|change|question|decision|feedback|stop|other [--task <id>] [--note \"<their intent>\"]`%s" % (
                MARK, lead, "it is" if len(ids) == 1 else "each is", " ".join(ids),
                "" if task is not None else " — new work: `harness task new \"<title>\" --from %s --due <when> "
                                            "--dod \"<acceptance>\"`" % waiting[-1]["id"]))
    if task is not None and task["state"] == "blocked" and task.get("blocked"):
        lines.append("%s %s is blocked on: %s. If this message provides it: `harness task unblock`."
                     % (MARK, task["id"], task["blocked"]["need"]))
    asked = auth.pending(project)
    if asked:
        lines.append("%s Waiting for the human's approval: %s." % (MARK, ", ".join(
            "%s (%s: %s)" % (request["id"], request["scenario"], util.truncate(request["what"], 50))
            for request in asked[:3])))
    if announce_mode and task is not None and mode != "open":
        lines.append("%s %s mode: %s" % (MARK, mode.capitalize(), " ".join(clock.GUIDANCE[mode][:4])))
    return "\n".join(lines)


def board(project) -> str:
    """Everything this engineer has open in this project, for a person to read."""
    moment = util.now()
    everything = tasks.all_tasks(project)
    in_hand = tasks.focused(project)
    lines = ["Engineer: %s" % identity_line(), "Now: %s" % util.local_stamp(moment), ""]

    lines.append("IN HAND")
    if in_hand is not None and in_hand["state"] in tasks.OPEN_STATES:
        lines.append("  %s — %s" % (_task_tag(in_hand, moment), in_hand["title"]))
        lines.append("    %s · %s" % (clock.line(in_hand, moment), dod_line(project, in_hand)))
        step = next_step(project, in_hand)
        if step:
            lines.append("    next: %s" % step)
        if in_hand.get("blocked"):
            lines.append("    blocked: %s — needs: %s" % (in_hand["blocked"]["reason"], in_hand["blocked"]["need"]))
    else:
        lines.append("  nothing")

    open_tasks = [task for task in everything
                  if task["state"] in tasks.OPEN_STATES and (in_hand is None or task["id"] != in_hand["id"])]
    open_tasks.sort(key=lambda task: tasks.sort_key(task, moment))
    lines += ["", "OPEN (by priority)"]
    if open_tasks:
        for task in open_tasks:
            extra = (" — needs: %s" % task["blocked"]["need"]) if task.get("blocked") else ""
            lines.append("  %s — %s — %s%s" % (_task_tag(task, moment), task["title"],
                                               clock.due_phrase(clock.status(task, moment)), extra))
    else:
        lines.append("  nothing")

    other_checkouts = tasks.elsewhere(project)
    if other_checkouts:
        lines += ["", "ELSEWHERE (this engineer's other checkouts of the project)"]
        for entry in other_checkouts:
            lines.append("  %s [%s] — %s — %s" % (entry["id"], entry["state"], entry["title"], entry["root"]))

    waiting = []
    for request in auth.pending(project):
        asked = util.human_delta(moment - util.parse_iso(request["created"]))
        waiting.append("  %s %s/%s — %s (asked %s ago) — approve: `harness auth approve %s`" % (
            request["id"], request["scenario"], request["scope"], util.truncate(request["what"], 70), asked,
            request["id"]))
    for message in inbox.untriaged(project):
        waiting.append("  %s untriaged — %s" % (message["id"], util.one_line(message["text"], 80)))
    if waiting:
        lines += ["", "WAITING"] + waiting

    held = leases.all_leases(project)
    if held:
        lines += ["", "HELD (leases)"]
        for lease in held:
            info = leases.describe(lease)
            due = "expired" if info["expired"] else "expires in %s" % util.human_delta(leases.expires_in(lease))
            lines.append("  %s %s %s — %s, %s%s" % (lease["id"], lease["kind"], util.truncate(lease["ref"], 50),
                                                   info["detail"], due,
                                                   (" — " + lease["task"]) if lease.get("task") else ""))

    closed = [task for task in everything if task["state"] in ("done", "cancelled") and task.get("closed")]
    closed.sort(key=lambda task: task["closed"], reverse=True)
    if closed:
        lines += ["", "RECENTLY CLOSED"]
        for task in closed[:5]:
            ago = util.human_delta(moment - util.parse_iso(task["closed"]))
            lines.append("  %s %s %s ago — %s" % (task["id"], task["state"], ago,
                                                  task.get("summary") or task["title"]))
    return "\n".join(lines)
