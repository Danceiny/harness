"""`harness retro`: what the journal says about how the engineer has been working.

Numbers first, then the few suggestions the numbers support. This is the raw
material for getting better: a pattern here becomes a lesson, and a lesson that
recurs becomes a check.
"""
from __future__ import annotations

import collections
import datetime as dt
import statistics

from . import journal, memory, util


def _top(counter, limit: int = 3) -> str:
    return ", ".join("%s ×%d" % (name, count) for name, count in counter.most_common(limit))


def summarize(days: int = 7, project=None) -> list:
    since = util.iso(util.now() - dt.timedelta(days=days))
    project_id = project.id if project is not None else None
    events = [event for event in journal.tail(limit=20000, project_id=None)
              if str(event.get("ts", "")) >= since
              and (project_id is None or event.get("project") in (None, project_id)
                   or event.get("project_id") in (project_id,))]
    by_kind = collections.defaultdict(list)
    for event in events:
        by_kind[event.get("kind", "")].append(event)

    lines = ["Retro — last %d day(s)%s" % (days, (" — project %s" % project_id) if project_id else "")]
    if not events:
        lines.append("Nothing recorded yet.")
        return lines
    suggestions = []

    opened = by_kind["task.new"]
    transitions = by_kind["task.state"]
    closed = [event for event in transitions if event.get("state") == "done"]
    stalled = [event for event in transitions if event.get("state") == "stalled"]
    cancelled = [event for event in transitions if event.get("state") == "cancelled"]
    blocked = [event for event in transitions if event.get("state") == "blocked"]
    created_at = {event.get("task"): event.get("ts") for event in opened}
    lead_times = []
    for event in closed:
        start = created_at.get(event.get("task"))
        if start:
            lead_times.append((util.parse_iso(event["ts"]) - util.parse_iso(start)).total_seconds())
    line = "Tasks: %d opened, %d done, %d cancelled, %d blocked, %d stalled" % (
        len(opened), len(closed), len(cancelled), len(blocked), len(stalled))
    if lead_times:
        line += "; median time to done %s" % util.human_delta(dt.timedelta(seconds=statistics.median(lead_times)))
    lines.append(line)
    if stalled:
        suggestions.append("%d task(s) stalled: read their handoffs, and write the cause down as a lesson "
                           "(`harness lesson add`)." % len(stalled))

    refusals = by_kind["stop.block"]
    if refusals or by_kind["stop.stall"]:
        open_items = collections.Counter(item for event in refusals for item in event.get("open") or [])
        lines.append("Stop gate: %d refusal(s)%s; %d stall(s)" % (
            len(refusals), (" — most often open: " + _top(open_items)) if open_items else "", len(by_kind["stop.stall"])))

    runs = by_kind["evidence"]
    if runs:
        failed = [event for event in runs if event.get("exit_code") not in (0, None)]
        failing = collections.Counter(event.get("label") or "run" for event in failed)
        lines.append("Verification: %d recorded run(s), %d failed%s" % (
            len(runs), len(failed), (" (" + _top(failing) + ")") if failing else ""))
        if failing.get("verify", 0) >= 3:
            suggestions.append("The project gate failed %d times: run the narrowest check that proves a change "
                               "first, the full gate once at the end." % failing["verify"])

    requests = by_kind["auth.request"]
    if requests or by_kind["auth.auto"] or by_kind["auth.deny"]:
        scenarios = collections.Counter(event.get("scenario") or "?" for event in requests)
        lines.append("Authorization: %d request(s)%s — %d approved, %d denied, %d automatic (standing grants), "
                     "%d refused by policy; %d standing grant(s) created" % (
                         len(requests), (" (" + _top(scenarios) + ")") if scenarios else "",
                         len(by_kind["auth.approve"]), len(by_kind["auth.denied"]), len(by_kind["auth.auto"]),
                         len(by_kind["auth.deny"]), len(by_kind["auth.promote"])))
        if len(by_kind["auth.denied"]) >= 2:
            suggestions.append("Requests were denied %d times: the agent is reaching for things the human does "
                               "not want; say so in memory (`harness memory add --type feedback`)."
                               % len(by_kind["auth.denied"]))

    delegated = by_kind["delegate"] + by_kind["drive.pass"]
    if delegated:
        tiers = collections.Counter(event.get("tier") or "?" for event in delegated)
        seconds = sum(float(event.get("duration_s") or 0) for event in delegated)
        share = 100.0 * tiers.get("flash", 0) / max(1, len(delegated))
        lines.append("Delegation: %d run(s) — %s; flash share %d%%; %s in all" % (
            len(delegated), _top(tiers, 4), round(share), util.human_delta(dt.timedelta(seconds=seconds))))
        if len(delegated) >= 5 and share < 60:
            suggestions.append("Only %d%% of delegated work went to the flash tier: keep the flagship for design, "
                               "review and hard bugs." % round(share))

    triaged = by_kind["inbox.triage"]
    if triaged:
        kinds = collections.Counter(event.get("message_kind") or "?" for event in triaged)
        lines.append("Human messages triaged: %d — %s" % (len(triaged), _top(kinds, 7)))

    learned = by_kind["lesson.add"]
    recurred = by_kind["lesson.again"]
    promoted = by_kind["lesson.promote"]
    if learned or recurred or promoted:
        lines.append("Lessons: %d new, %d recurred, %d promoted to checks" % (len(learned), len(recurred), len(promoted)))
    pending = [lesson for lesson in memory.lessons(project_id, include_promoted=False) if lesson["count"] > 1]
    for lesson in pending[:3]:
        suggestions.append("Lesson %s came back %d times and is still prose: "
                           "`harness lesson promote %s --check \"<command that fails when it happens>\"`."
                           % (lesson["id"], lesson["count"], lesson["id"]))

    waived = by_kind["dod.waive"]
    if waived:
        lines.append("Waivers: %d Definition-of-Done item(s) waived" % len(waived))
        if len(waived) >= 3:
            suggestions.append("%d items were waived: an item that is always waived is the wrong item — change "
                               "the project's Definition of Done." % len(waived))

    if suggestions:
        lines.append("")
        lines.append("Suggestions")
        lines += ["- " + suggestion for suggestion in suggestions]
    return lines
