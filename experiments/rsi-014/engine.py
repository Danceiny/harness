#!/usr/bin/env python3
"""RSI-014 (#88): the deferral state machine and offline replay.

A replay is a sequence of events, each with an explicit `at` instant and an `event_id`. The
engine applies them in order against a persisted state file (`harness.rsi014.state/v1`), so a
second run, a duplicate signal or a restart sees the same state and never creates a second task.

Events (in a world file's `events` array):

  signal      signal_kind in relevant_change | blockage_worsened | window_moved_earlier.
              Triggers an immediate review (recheck_due); a window moved earlier recomputes the
              latest start from the new window's start.
  review      observed changes compared with the trigger; `trigger_met` true/false. Records the
              review count and cost; a review never reruns the experiment when the trigger is
              not met. The next review is min(now + cadence, latest start, wait cap).
  tick        advance time: detect an overdue item (latest start, wait cap, review allowance,
              cost cap) and hand it to the fallback executor once.
  decide      a person with authority decides an overdue item: execute_fallback | stop | replan.
              A replan records the reason, the decision maker, the new cap and keeps the original
              start, cumulative wait cost and every extension.
  pause / resume                  manual pause (paused time is not charged as wait cost).
  authorization_needed / authorization_granted   waiting for authorization, kept separate.
  restart     reload state from disk and re-evaluate at `at` (recognises overdue without a new task).

Standard library Python only; no wall clock, no network, no model calls, no dispatch.
"""

from __future__ import annotations

import argparse
import copy
import json
import os
import sys
from datetime import timedelta

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import clock  # noqa: E402

STATE_SCHEMA = "harness.rsi014.state/v1"
# trigger_met: the waited-for condition arrived, so the wait is over and cannot expire later.
CLOSED_STATES = tuple(clock.TERMINAL_STATES) + ("trigger_met",)


def load_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def write_json(path, doc):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)
        handle.write("\n")


def new_deferral(record):
    live = copy.deepcopy(record)
    live.setdefault("state", "strategic_wait")
    live.setdefault("reviews_used", 0)
    live.setdefault("excluded_seconds", 0.0)
    live.setdefault("tracked_at", None)
    live.setdefault("state_seconds", {})
    live.setdefault("expired_at", None)
    live.setdefault("expired_reasons", [])
    live.setdefault("handoff_task", None)
    return {
        "record": live,
        "original_started_at": record["started_at"],
        "original_wait_cap_at": record["wait_cap_at"],
        "reviews": [],
        "extensions": [],
        "decisions": [],
    }


def initial_state(world):
    deferrals = {}
    for record in world.get("deferrals", []):
        gaps = clock.validate(record)
        if gaps:
            deferrals[record.get("id", "?")] = {"gaps": gaps, "refused": True, "record": record}
        else:
            deferrals[record["id"]] = new_deferral(record)
    return {
        "schema": STATE_SCHEMA,
        "org": world.get("org", ""),
        "deferrals": deferrals,
        "tasks": [],
        "journal": [],
        "seen_event_ids": [],
    }


def _entry(deferral_id, at, event, outcome, **extra):
    row = {
        "at": at,
        "event_id": event.get("event_id", ""),
        "event": event.get("kind", ""),
        "deferral_id": deferral_id,
        "outcome": outcome,
    }
    row.update(extra)
    return row


def _tracked_enter(record, state, at):
    """Enter a tracked state (manual_pause / awaiting_authorization), closing the previous one."""
    if record.get("state") in clock.TRACKED_STATES and record.get("tracked_at"):
        _tracked_leave(record, at)
    record["state"] = state
    record["tracked_at"] = clock.format_instant(at)


def _tracked_leave(record, at):
    """Leave the current tracked state: add its seconds to its bucket; a manual pause is excluded
    from wait cost."""
    state = record.get("state")
    tracked_at = record.get("tracked_at")
    if state in clock.TRACKED_STATES and tracked_at:
        delta = max(0.0, (at - clock.parse_instant(tracked_at)).total_seconds())
        buckets = dict(record.get("state_seconds", {}))
        buckets[state] = round(float(buckets.get(state, 0.0)) + delta, 3)
        record["state_seconds"] = buckets
        if state in clock.EXCLUDED_FROM_WAIT_COST:
            record["excluded_seconds"] = float(record.get("excluded_seconds", 0.0)) + delta
    record["tracked_at"] = None


def _handoff(state, deferral_id, d, at, reasons):
    """Hand an overdue item to the fallback executor, once. Never creates a second task."""
    live = d["record"]
    if live.get("state") == "expired_overdue":
        return live.get("handoff_task")
    _tracked_leave(live, clock.parse_instant(at))
    live["state"] = "expired_overdue"
    live["expired_at"] = live.get("expired_at") or at
    live["expired_reasons"] = reasons
    if live.get("handoff_task") is None:
        task_id = f"fallback:{deferral_id}"
        live["handoff_task"] = task_id
        state["tasks"].append(
            {
                "id": task_id,
                "deferral_id": deferral_id,
                "kind": "fallback_handoff",
                "executor": live["fallback_executor"],
                "fallback": live["fallback"],
                "created_at": at,
            }
        )
    return live["handoff_task"]


def apply_event(state, event):
    at_raw = event["at"]
    at = clock.parse_instant(at_raw)
    event_id = event.get("event_id", "")
    kind = event.get("kind", "")
    # Idempotency: an event id already applied is a duplicate - no state change, no new task.
    if event_id and event_id in state["seen_event_ids"]:
        return _entry(event.get("deferral_id", ""), at_raw, event, "duplicate", duplicate=True)
    deferral_id = event.get("deferral_id")
    if deferral_id is None:
        ids = list(state["deferrals"].keys())
        if len(ids) == 1:
            deferral_id = ids[0]
        else:
            raise ValueError("event names no deferral_id and the world has several")
    if deferral_id not in state["deferrals"]:
        raise ValueError(f"event names unknown deferral {deferral_id!r}")
    d = state["deferrals"][deferral_id]
    if d.get("refused"):
        return _entry(deferral_id, at_raw, event, "refused", gaps=d["gaps"])

    live_state = d["record"].get("state", "strategic_wait")
    if live_state in CLOSED_STATES and kind not in ("restart",):
        # A closed item (fallback executed, stopped, or trigger met) is not reopened by signals or ticks.
        return _entry(deferral_id, at_raw, event, "noop_" + live_state, terminal=True)
    if live_state == "expired_overdue" and kind not in ("decide", "tick", "restart"):
        # Nothing resumes an expired item by itself: a signal, review, pause, resume or
        # authorization notice is recorded as ignored until a person decides.
        return _entry(
            deferral_id,
            at_raw,
            event,
            "expired_overdue",
            ignored_while_expired=True,
            handoff_task=d["record"].get("handoff_task"),
        )
    if kind == "signal":
        return _apply_signal(state, deferral_id, d, event, at, at_raw)
    if kind == "review":
        return _apply_review(state, deferral_id, d, event, at, at_raw)
    if kind == "tick":
        return _apply_tick(state, deferral_id, d, at, at_raw)
    if kind == "decide":
        return _apply_decide(state, deferral_id, d, event, at, at_raw)
    if kind == "pause":
        if live_state != "expired_overdue":
            _tracked_enter(d["record"], "manual_pause", at)
        return _entry(deferral_id, at_raw, event, "manual_pause", decided_by=event.get("decided_by", ""))
    if kind == "resume":
        if live_state == "expired_overdue":
            return _entry(deferral_id, at_raw, event, "expired_overdue", handoff_task=d["record"].get("handoff_task"))
        _tracked_leave(d["record"], at)
        d["record"]["state"] = "strategic_wait"
        return _entry(deferral_id, at_raw, event, "resumed", decided_by=event.get("decided_by", ""))
    if kind == "authorization_needed":
        if live_state != "expired_overdue":
            _tracked_enter(d["record"], "awaiting_authorization", at)
        return _entry(deferral_id, at_raw, event, "awaiting_authorization", who=event.get("who", ""))
    if kind == "authorization_granted":
        if live_state == "expired_overdue":
            return _entry(deferral_id, at_raw, event, "expired_overdue", handoff_task=d["record"].get("handoff_task"))
        _tracked_leave(d["record"], at)
        d["record"]["state"] = "strategic_wait"
        return _entry(deferral_id, at_raw, event, "authorization_granted", decided_by=event.get("decided_by", ""))
    if kind == "restart":
        # Reloaded from persisted state: the same overdue recognition, with no new task.
        status = clock.status_at(d["record"], at_raw)
        if status["expired"] and d["record"]["state"] not in clock.TERMINAL_STATES and d["record"]["state"] != "expired_overdue":
            _handoff(state, deferral_id, d, at_raw, status["expired_reasons"])
        return _entry(
            deferral_id,
            at_raw,
            event,
            "restart_" + d["record"]["state"],
            overdue_by_seconds=status["overdue_by_seconds"],
            expired=status["expired"],
            expired_reasons=status["expired_reasons"],
            handoff_task=d["record"].get("handoff_task"),
        )
    raise ValueError(f"unknown event kind {kind!r}")


def _apply_signal(state, deferral_id, d, event, at, at_raw):
    signal_kind = event.get("signal_kind", "")
    if signal_kind not in clock.SIGNAL_KINDS:
        raise ValueError(f"unknown signal_kind {signal_kind!r}; expected one of {clock.SIGNAL_KINDS}")
    changed_window = None
    if signal_kind == "window_moved_earlier":
        previous = clock.schedule(d["record"])["window_latest_start_at"]
        if event.get("window_start_at"):
            d["record"].setdefault("commitment", {})["window_start_at"] = event["window_start_at"]
        new_schedule = clock.schedule(d["record"])
        changed_window = {
            "previous_window_latest_start_at": previous,
            "new_window_latest_start_at": new_schedule["window_latest_start_at"],
            "new_latest_start_at": new_schedule["latest_start_at"],
        }
    # Immediate review: the next scheduled review is now; any pause/auth wait ends here.
    _tracked_leave(d["record"], at)
    d["record"]["next_review_at"] = clock.format_instant(at)
    d["record"]["state"] = "recheck_due"
    status = clock.status_at(d["record"], at_raw)
    expired = status["expired"]
    task = None
    if expired:
        task = _handoff(state, deferral_id, d, at_raw, status["expired_reasons"])
    return _entry(
        deferral_id,
        at_raw,
        event,
        "expired_overdue" if expired else "recheck_due_immediately",
        signal_kind=signal_kind,
        detail=event.get("detail", ""),
        window=changed_window,
        expired_reasons=status["expired_reasons"],
        handoff_task=task,
        next_review_at=d["record"]["next_review_at"],
    )


def _apply_review(state, deferral_id, d, event, at, at_raw):
    live = d["record"]
    if not clock.can_afford_review(live, at_raw):
        status = clock.status_at(live, at_raw)
        reasons = list(status["expired_reasons"]) or ["review_budget_exhausted"]
        task = _handoff(state, deferral_id, d, at_raw, reasons)
        return _entry(
            deferral_id,
            at_raw,
            event,
            "expired_overdue",
            expired_reasons=reasons,
            handoff_task=task,
        )
    trigger_met = bool(event.get("trigger_met", False))
    live["reviews_used"] = int(live.get("reviews_used", 0)) + 1
    d["reviews"].append(
        {
            "at": at_raw,
            "event_id": event.get("event_id", ""),
            "observed": event.get("observed", ""),
            "changes": list(event.get("changes", [])),
            "trigger_met": trigger_met,
            "rerun_experiment": False,
            "rerun_requested": bool(event.get("rerun_experiment", False)),
        }
    )
    # Next review: min(now + cadence, latest start, wait cap).
    cadence = float(live.get("cadence_days", clock.DEFAULT_CADENCE_DAYS))
    next_by_cadence = at + timedelta(days=cadence)
    sched = clock._schedule(live)
    bound = min(next_by_cadence, sched["latest_start_at"] or next_by_cadence, sched["wait_cap_at"])
    live["next_review_at"] = clock.format_instant(bound)
    if trigger_met:
        live["state"] = "trigger_met"
    else:
        live["state"] = "strategic_wait"
    status = clock.status_at(live, at_raw)
    expired = status["expired"] and not trigger_met
    if expired:
        _handoff(state, deferral_id, d, at_raw, status["expired_reasons"])
    return _entry(
        deferral_id,
        at_raw,
        event,
        "trigger_met" if trigger_met else ("expired_overdue" if expired else "recheck_no_change"),
        reviews_used=live["reviews_used"],
        trigger_met=trigger_met,
        rerun_experiment=False,
        next_review_at=live["next_review_at"],
        cost_spent_micro=clock.spend_micro(live, at_raw),
        expired_reasons=status["expired_reasons"],
    )


def _apply_tick(state, deferral_id, d, at, at_raw):
    live = d["record"]
    status = clock.status_at(live, at_raw)
    if live["state"] in CLOSED_STATES:
        return _entry(deferral_id, at_raw, {"kind": "tick"}, "noop_" + live["state"])
    if not status["expired"]:
        return _entry(
            deferral_id,
            at_raw,
            {"kind": "tick"},
            status["state"],
            overdue_by_seconds=0,
            next_review_at=status["next_review_at"],
            cost_spent_micro=status["cost_spent_micro"],
        )
    task = _handoff(state, deferral_id, d, at_raw, status["expired_reasons"])
    return _entry(
        deferral_id,
        at_raw,
        {"kind": "tick"},
        "expired_overdue",
        expired_reasons=status["expired_reasons"],
        overdue_by_seconds=status["overdue_by_seconds"],
        cost_spent_micro=status["cost_spent_micro"],
        handoff_task=task,
    )


def _apply_decide(state, deferral_id, d, event, at, at_raw):
    live = d["record"]
    decision = event.get("decision", "")
    decided_by = event.get("decided_by", "")
    reason = event.get("reason", "")
    if decision not in ("execute_fallback", "stop", "replan"):
        raise ValueError(f"unknown decision {decision!r}")
    if not decided_by.strip():
        raise ValueError("a decision needs a human decision maker (decided_by)")
    if live["state"] != "expired_overdue":
        probe = clock.status_at(live, at_raw)
        if probe["expired"]:
            _handoff(state, deferral_id, d, at_raw, probe["expired_reasons"])
        else:
            raise ValueError("decide applies only to an expired item handed to the fallback executor")
    if decision == "replan":
        if not reason.strip():
            raise ValueError("a replan needs a reason")
        previous_cap = live["wait_cap_at"]
        previous_delivery = (live.get("commitment") or {}).get("delivery_at")
        if event.get("new_wait_cap_at"):
            live["wait_cap_at"] = event["new_wait_cap_at"]
        if event.get("new_delivery_at"):
            live.setdefault("commitment", {})["delivery_at"] = event["new_delivery_at"]
        if event.get("new_window_start_at"):
            live.setdefault("commitment", {})["window_start_at"] = event["new_window_start_at"]
        if event.get("new_next_review_at"):
            live["next_review_at"] = event["new_next_review_at"]
        d["extensions"].append(
            {
                "at": at_raw,
                "decided_by": decided_by,
                "reason": reason,
                "previous_wait_cap_at": previous_cap,
                "new_wait_cap_at": live["wait_cap_at"],
                "previous_delivery_at": previous_delivery,
                "new_delivery_at": (live.get("commitment") or {}).get("delivery_at"),
                "original_started_at": d["original_started_at"],
                "cumulative_wait_cost_micro": clock.spend_micro(live, at_raw),
                "expired_reasons": list(live.get("expired_reasons", [])),
            }
        )
        live["state"] = "strategic_wait"
        live["expired_at"] = None
        live["expired_reasons"] = []
        live["handoff_task"] = None
        return _entry(
            deferral_id,
            at_raw,
            event,
            "replanned",
            decided_by=decided_by,
            reason=reason,
            new_wait_cap_at=live["wait_cap_at"],
            cumulative_wait_cost_micro=clock.spend_micro(live, at_raw),
        )
    live["state"] = "expired_fallback" if decision == "execute_fallback" else "expired_stop"
    cost = clock.spend_micro(live, at_raw)
    d["decisions"].append(
        {
            "at": at_raw,
            "decision": decision,
            "decided_by": decided_by,
            "reason": reason,
            "cumulative_wait_cost_micro": cost,
            "reviews_used": live.get("reviews_used", 0),
            "original_started_at": d["original_started_at"],
            "extensions": copy.deepcopy(d["extensions"]),
        }
    )
    return _entry(
        deferral_id,
        at_raw,
        event,
        live["state"],
        decided_by=decided_by,
        reason=reason,
        cumulative_wait_cost_micro=cost,
        reviews_used=live.get("reviews_used", 0),
        original_started_at=d["original_started_at"],
    )


def replay(world, state=None, out_state_path=None):
    state = state or initial_state(world)
    decisions = []
    for event in world.get("events", []):
        entry = apply_event(state, event)
        decisions.append(entry)
        state["journal"].append(entry)
        event_id = event.get("event_id", "")
        if event_id and event_id not in state["seen_event_ids"]:
            state["seen_event_ids"].append(event_id)
    if out_state_path:
        write_json(out_state_path, state)
    return state, decisions


def snapshot(state, at):
    """The status of every deferral at `at`, read-only."""
    rows = []
    for deferral_id, d in sorted(state["deferrals"].items()):
        if d.get("refused"):
            rows.append({"deferral_id": deferral_id, "refused": True, "gaps": d["gaps"]})
            continue
        status = clock.status_at(d["record"], at)
        rows.append(
            {
                "deferral_id": deferral_id,
                "state": status["state"],
                "expired": status["expired"],
                "expired_reasons": status["expired_reasons"],
                "overdue_by_seconds": status["overdue_by_seconds"],
                "cost_spent_micro": status["cost_spent_micro"],
                "reviews_used": d["record"].get("reviews_used", 0),
                "next_review_at": status["next_review_at"],
                "schedule": status["schedule"],
                "handoff_task": d["record"].get("handoff_task"),
                "extensions": len(d["extensions"]),
            }
        )
    return rows


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-014 deferral state machine and offline replay")
    sub = parser.add_subparsers(dest="command", required=True)

    p_replay = sub.add_parser("replay", help="Replay a world's events against a state file")
    p_replay.add_argument("--world", required=True)
    p_replay.add_argument("--state", default="")
    p_replay.add_argument("--out", default="")
    p_replay.add_argument("--at", default="", help="instant to snapshot at (default: world as_of)")

    p_status = sub.add_parser("status", help="Read-only status of the persisted state at --now")
    p_status.add_argument("--state", required=True)
    p_status.add_argument("--now", required=True)

    args = parser.parse_args(argv)
    if args.command == "replay":
        world = load_json(args.world)
        state = load_json(args.state) if args.state and os.path.exists(args.state) else None
        new_state, decisions = replay(world, state, args.out or None)
        at = args.at or world.get("as_of") or world["events"][-1]["at"]
        print(
            json.dumps(
                {"deferrals": snapshot(new_state, at), "decisions": decisions, "tasks": new_state["tasks"]},
                indent=2,
                ensure_ascii=False,
            )
        )
        return 0
    if args.command == "status":
        state = load_json(args.state)
        print(json.dumps(snapshot(state, args.now), indent=2, ensure_ascii=False))
        return 0
    return 2


if __name__ == "__main__":
    sys.exit(main())
