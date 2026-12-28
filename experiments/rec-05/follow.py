"""REC-05 (#423): a reference host that does exactly what the plan says.

The scheduler only decides; this is the other half, written so that the two can be run against each
other offline. Given the world's events (requests, facts, harm, withdrawals) it feeds them to
`schedule.Engine` one at a time, asks for the plan at each moment, starts every unit the plan
dispatches — in the plan's order, at that moment — and reports `done` after the unit's duration.
It never starts anything the plan did not dispatch.

What it is for:

  * a closed loop in which the plan's own promises can be checked — the concurrency limit, and
    that no unit is overtaken once it has been promoted;
  * a worked answer to "what does a host do with this report", in about a hundred lines.

What it is not: a measurement. Its starts are simulated actions at simulated times; nothing here
says how long real work takes or what a real dispatch would have saved.

  python3 -B follow.py FILE [--max-concurrent N] [--promote-after SECONDS] [--duration SECONDS]

`FILE` holds the world's events as a JSON array, an object with a `world` list, or JSON Lines.
A `request` may carry `estimate` (seconds of work); the scheduler ignores it, the host does not.
Standard library only.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from collections import deque
from datetime import timedelta

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import schedule  # noqa: E402

WORLD_KINDS = ("request", "withdraw", "satisfied", "unsatisfied", "harm", "cleared")


def follow(world, policy=None, duration=1800, outcomes=None, origin="synthetic"):
    """Run the world through a host that follows the plan. Returns the whole stream it fed, the
    timeline, every plan it saw, the limit violations (none, if the scheduler is sound) and the
    final report. `outcomes` maps a unit key to the result of each of its attempts
    (`done`, `failed`, `aborted`); anything not named ends `done`."""
    engine = schedule.Engine(policy)
    outcomes = outcomes or {}
    queue = deque(world)
    events, timeline, plans, violations = [], [], [], []
    running = {}     # key -> (when it ends, the result it ends with)
    estimates = {}   # key -> seconds of work, from the first request that named it
    attempts = {}    # key -> how often the host has started it
    last = None
    for event in world:
        at = schedule.parse_moment(event.get("at"), "at")
        if last is not None and at < last:
            raise ValueError("the world's events must be in time order: %r is before the one before it" % (event,))
        last = at
    counter = {"seq": 0, "host": 0}

    def emit(event, at, hosted):
        counter["seq"] += 1
        fed = dict(event)
        if not hosted:
            fed["world_seq"] = event.get("seq")  # where the world put it; the host renumbers the stream
        fed["seq"] = counter["seq"]
        fed["at"] = schedule.format_moment(at)
        if hosted:
            counter["host"] += 1
            fed["id"] = "host-%d" % counter["host"]
            fed["origin"] = origin
        engine.feed(fed)
        entry = engine.audit[-1]
        if entry["outcome"] != "accepted":
            raise RuntimeError("the reference host fed an event the scheduler refused: %r (%s)"
                               % (fed, entry.get("detail")))
        events.append(fed)
        return fed

    def plan(at):
        todo = engine.todo(now=schedule.format_moment(at))
        plans.append({
            "at": todo["as_of"],
            "running": list(todo["running"]),
            "dispatch": [entry["key"] for entry in todo["dispatch"]],
            "deferred": list(todo["deferred"]),
        })
        if len(todo["dispatch"]) + len(todo["running"]) > engine.policy["max_concurrent"]:
            violations.append({"at": todo["as_of"], "dispatch": len(todo["dispatch"]),
                               "running": len(todo["running"])})
        for entry in todo["dispatch"]:
            key = entry["key"]
            fed = emit({"kind": "start", "key": key}, at, True)
            attempt = attempts.get(key, 0)
            attempts[key] = attempt + 1
            results = outcomes.get(key) or []
            result = results[attempt] if attempt < len(results) else "done"
            running[key] = (at + timedelta(seconds=estimates.get(key, duration)), result)
            timeline.append({
                "at": fed["at"], "seq": fed["seq"], "event": "start", "key": key,
                "ready_since": schedule.format_moment(engine.units[key]["starts"][-1]["ready_since"]),
                "damage": entry["damage"], "lane": entry["lane"], "waiting": entry["waiting"],
                "attempt": attempt + 1,
            })

    while queue or running:
        moments = []
        if queue:
            moments.append(schedule.parse_moment(queue[0]["at"]))
        if running:
            moments.append(min(ends for ends, _ in running.values()))
        at = min(moments)
        for key in sorted(key for key, (ends, _) in running.items() if ends <= at):
            ends, result = running.pop(key)
            fed = emit({"kind": "done", "key": key, "result": result}, ends, True)
            timeline.append({"at": fed["at"], "seq": fed["seq"], "event": "done", "key": key,
                             "result": result})
            plan(ends)
        while queue and schedule.parse_moment(queue[0]["at"]) == at:
            event = queue.popleft()
            if event.get("kind") not in WORLD_KINDS:
                raise ValueError("the world's events are %s, not %r" % (", ".join(WORLD_KINDS), event.get("kind")))
            fed = emit(event, at, False)
            if event["kind"] == "request" and isinstance(event.get("estimate"), int) \
                    and not isinstance(event.get("estimate"), bool) and event["estimate"] >= 0:
                estimates.setdefault(schedule.unit_key(event["what"], event["scope"]), event["estimate"])
            timeline.append({"at": fed["at"], "seq": fed["seq"], "event": event["kind"],
                             "id": event.get("id")})
            plan(at)
    return {
        "events": events,
        "timeline": timeline,
        "plans": plans,
        "violations": violations,
        "report": engine.plan(),
    }


def overtaking(report):
    """Every start that jumped a unit whose wait had begun earlier: `(W, U)` where W was started
    before U although W's wait began after U's. `after_promotion` is true when W's wait began at
    or after the moment U was promoted — the one case the starvation bound forbids."""
    promote = timedelta(seconds=report["policy"]["promote_after"])
    starts = []
    for unit in report["units"]:
        for start in unit["starts"]:
            starts.append({
                "seq": start["seq"],
                "key": unit["key"],
                "at": schedule.parse_moment(start["at"]),
                "ready_since": schedule.parse_moment(start["ready_since"]),
            })
    starts.sort(key=lambda start: start["seq"])
    found = []
    for index, late in enumerate(starts):
        for early in starts[:index]:
            if early["ready_since"] <= late["ready_since"]:
                continue
            found.append({
                "ahead": early["key"],
                "behind": late["key"],
                "ahead_ready_since": schedule.format_moment(early["ready_since"]),
                "behind_ready_since": schedule.format_moment(late["ready_since"]),
                "ahead_started_at": schedule.format_moment(early["at"]),
                "behind_started_at": schedule.format_moment(late["at"]),
                "after_promotion": early["ready_since"] >= late["ready_since"] + promote,
            })
    return found


def load_world(text):
    """`(events, policy, duration)` from a JSON array, JSON Lines, or a scenario file: an object
    with a `world` list and, if it has them, the `policy` and `duration` to run it under."""
    text = text.strip()
    if not text:
        return [], None, None
    try:
        parsed = json.loads(text)
    except ValueError:
        return [json.loads(line) for line in text.splitlines() if line.strip()], None, None
    if isinstance(parsed, dict) and "world" in parsed:
        return parsed["world"], parsed.get("policy"), parsed.get("duration")
    if isinstance(parsed, list):
        return parsed, None, None
    raise ValueError("the world is a JSON array, an object with a `world` list, or JSON Lines")


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="follow.py",
        description="REC-05: a reference host that follows the plan. Prints the timeline; writes nothing.",
    )
    parser.add_argument("file", nargs="?", default="-", help="the world's events (default: stdin)")
    parser.add_argument("--max-concurrent", type=int)
    parser.add_argument("--promote-after", type=int)
    parser.add_argument("--duration", type=int, help="seconds of work per unit (default: the file's, else 1800)")
    parser.add_argument("--quiet", action="store_true", help="the summary line only")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    overrides = {name: getattr(args, name) for name in ("max_concurrent", "promote_after")
                 if getattr(args, name) is not None}
    try:
        with open(args.file, "r", encoding="utf-8") if args.file != "-" else sys.stdin as handle:
            world, policy, duration = load_world(handle.read())
        policy = dict(policy or {})
        policy.update(overrides)
        if args.duration is not None:
            duration = args.duration
        run = follow(world, policy=policy or None, duration=1800 if duration is None else duration)
    except (ValueError, OSError, RuntimeError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2
    if not args.quiet:
        for row in run["timeline"]:
            if row["event"] == "start":
                print("%s  start %s  [damage %d · %s · waiting %ds · attempt %d]"
                      % (row["at"], row["key"], row["damage"], row["lane"], row["waiting"], row["attempt"]))
            elif row["event"] == "done":
                print("%s  done  %s  [%s]" % (row["at"], row["key"], row["result"]))
            else:
                print("%s  %s %s" % (row["at"], row["event"], row.get("id") or ""))
    starts = sum(1 for row in run["timeline"] if row["event"] == "start")
    dones = sum(1 for row in run["timeline"] if row["event"] == "done")
    jumps = overtaking(run["report"])
    print("rec05-follow-ok events=%d starts=%d dones=%d violations=%d overtakes=%d after_promotion=%d"
          % (len(run["events"]), starts, dones, len(run["violations"]), len(jumps),
             sum(1 for jump in jumps if jump["after_promotion"])))
    return 0 if not run["violations"] and not any(jump["after_promotion"] for jump in jumps) else 1


if __name__ == "__main__":
    sys.exit(main())
