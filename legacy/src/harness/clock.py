"""Time sense.

A model has no clock: left alone it works the same way whether one hour or one
week remains. Every prompt therefore carries the wall-clock time, the time left
on the task in hand and a *mode* derived from it, and each mode says what to do
differently: how much to plan, how wide to fan out, how deep to verify, how long
to wait for a human.
"""
from __future__ import annotations

import datetime as dt

from . import util

MODES = ("overdue", "blitz", "sprint", "standard", "deep", "open")

# Upper bound of each mode, in seconds of time left.
_BOUNDS = (("blitz", 3600), ("sprint", 4 * 3600), ("standard", 24 * 3600))

GUIDANCE = {
    "overdue": (
        "The deadline has passed. Tell the human now: what is done, what is left, the new estimate — or cut scope.",
        "Then work as in blitz mode until it lands.",
    ),
    "blitz": (
        "Under an hour. One goal: cut scope to the must-have and say what you cut.",
        "Fan out now: anything independent runs in parallel (subagents, background commands).",
        "Verify narrowly: the one check that proves the change, then the project gate once. No audits, no refactors.",
        "Never wait: if something needs the human, ask once (urgent) and take the branch that can be undone.",
        "Use the flagship model directly for the hard part; skip delegation overhead for small steps.",
    ),
    "sprint": (
        "A few hours. Plan in five minutes, write the plan in the handoff, then execute.",
        "Two or three parallel lanes at most; integrate early.",
        "Verify each lane with its own tests, then the project gate once at the end.",
        "Wait for a human at most ~15 minutes, with other work in hand; then take the reversible branch.",
        "Delegate mechanical work to the flash tier; keep design and review on the flagship.",
    ),
    "standard": (
        "Within a day. Write the plan and the acceptance in the handoff before coding.",
        "Delegate execution to the flash tier, review with the flagship; parallel lanes where files do not overlap.",
        "Walk the whole test pyramid: unit, integration, API, end to end.",
        "Batch questions to the human; wait up to ~2 hours with other work in hand.",
        "Fix what you find on the way: defects, dead code, stale tests.",
    ),
    "deep": (
        "More than a day. Design first: alternatives, trade-offs, a decision record.",
        "Build the checks and tools that repay themselves over the task; pay down the debt you touch.",
        "Work in checkpoints; keep the handoff current — expect another model or machine to continue.",
        "Authorizations can wait up to a working day; batch them and keep other lanes moving.",
        "Spend flagship time on architecture and review; everything else goes to the flash tier.",
    ),
    "open": (
        "No deadline is set: work at the standard pace, and set one if the task grows (`harness task due`).",
    ),
}

# How long to wait for a human answer before taking the branch that can be undone.
WAIT_BUDGET = {
    "overdue": dt.timedelta(0),
    "blitz": dt.timedelta(0),
    "sprint": dt.timedelta(minutes=15),
    "standard": dt.timedelta(hours=2),
    "deep": dt.timedelta(hours=8),
    "open": dt.timedelta(hours=2),
}


def mode_for(remaining: dt.timedelta | None) -> str:
    if remaining is None:
        return "open"
    seconds = remaining.total_seconds()
    if seconds < 0:
        return "overdue"
    for name, bound in _BOUNDS:
        if seconds <= bound:
            return name
    return "deep"


def status(task: dict | None, moment: dt.datetime | None = None) -> dict:
    """Where the task stands in time."""
    moment = moment or util.now()
    out = {"now": moment, "deadline": None, "remaining": None, "elapsed": None, "used": None, "mode": "open"}
    if not task:
        return out
    started = util.parse_iso(task["started"]) if task.get("started") else None
    if started:
        out["elapsed"] = moment - started
    if task.get("deadline"):
        deadline = util.parse_iso(task["deadline"])
        out["deadline"] = deadline
        out["remaining"] = deadline - moment
        origin = started or util.parse_iso(task["created"])
        budget = (deadline - origin).total_seconds()
        if budget > 0:
            out["used"] = max(0.0, min(9.99, (moment - origin).total_seconds() / budget))
    out["mode"] = mode_for(out["remaining"])
    return out


def due_phrase(state: dict) -> str:
    remaining = state["remaining"]
    if remaining is None:
        return "no deadline"
    if remaining.total_seconds() < 0:
        return "overdue by %s" % util.human_delta(-remaining)
    return "due in %s" % util.human_delta(remaining)


def line(task: dict | None, moment: dt.datetime | None = None) -> str:
    """``due in 3h10m [sprint] · 42% of the time used`` — the part of a prompt line about time."""
    state = status(task, moment)
    text = "%s [%s]" % (due_phrase(state), state["mode"])
    if state["used"] is not None and state["remaining"] is not None and state["remaining"].total_seconds() >= 0:
        text += " · %d%% of the time used" % round(state["used"] * 100)
    return text


def presence(project, moment: dt.datetime | None = None, window_minutes: int = 15):
    """Is the human around? (``here`` | ``recent`` | ``away`` | ``unknown``, time since they last spoke)."""
    from . import inbox

    moment = moment or util.now()
    messages = inbox.messages(project)
    if not messages:
        return "unknown", None
    try:
        age = moment - util.parse_iso(messages[-1]["at"])
    except util.HarnessError:
        return "unknown", None
    if age <= dt.timedelta(minutes=window_minutes):
        return "here", age
    if age <= dt.timedelta(hours=2):
        return "recent", age
    return "away", age


def render(task: dict | None, project=None, moment: dt.datetime | None = None, with_guidance: bool = True) -> str:
    """The full clock report (`harness clock`)."""
    moment = moment or util.now()
    state = status(task, moment)
    lines = ["Now: %s (%s)" % (util.local_stamp(moment), util.iso(moment))]
    if task:
        lines.append("Task: %s — %s" % (task["id"], task["title"]))
        if state["deadline"] is not None:
            lines.append("Due: %s — %s" % (util.local_stamp(state["deadline"]), due_phrase(state)))
        else:
            lines.append("Due: no deadline")
        if state["elapsed"] is not None:
            used = (" (%d%% of the time used)" % round(state["used"] * 100)) if state["used"] is not None else ""
            lines.append("Elapsed: %s%s" % (util.human_delta(state["elapsed"]), used))
    else:
        lines.append("Task: none in hand")
    if project is not None:
        where, age = presence(project, moment)
        if age is not None:
            lines.append("Human: last spoke %s ago (%s)" % (util.human_delta(age), where))
    lines.append("Mode: %s — wait for a human at most %s before taking the branch that can be undone" % (
        state["mode"], util.human_delta(WAIT_BUDGET[state["mode"]]) if WAIT_BUDGET[state["mode"]] else "0m"))
    if with_guidance:
        lines += ["  - " + text for text in GUIDANCE[state["mode"]]]
    return "\n".join(lines)
