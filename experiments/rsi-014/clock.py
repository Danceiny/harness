#!/usr/bin/env python3
"""RSI-014 (#88): the deferral clock's rules - parsing, validation, back-scheduling, status.

Pure functions over plain dicts: nothing here reads the wall clock, the network or the
filesystem. The caller supplies the instant `now`; every timestamp is RFC 3339 with an offset.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

SCHEMA = "harness.rsi014.deferral/v1"
WORLD_SCHEMA = "harness.rsi014.world/v1"
DEFAULT_CADENCE_DAYS = 7
MAX_CADENCE_DAYS = 7

STATES = (
    "strategic_wait",
    "manual_pause",
    "awaiting_authorization",
    "recheck_due",
    "trigger_met",
    "expired_overdue",
    "expired_fallback",
    "expired_stop",
    "refused",
)
TERMINAL_STATES = ("expired_fallback", "expired_stop")
SIGNAL_KINDS = ("relevant_change", "blockage_worsened", "window_moved_earlier")
EFFORT_FIELDS = ("implementation_hours", "reverify_hours", "rollback_hours")


def parse_instant(text):
    """Parse an RFC 3339 instant that carries a timezone offset; naive times are refused."""
    if not isinstance(text, str) or not text.strip():
        raise ValueError("expected an RFC 3339 instant with a timezone offset")
    raw = text.strip()
    normalized = raw[:-1] + "+00:00" if raw.endswith(("Z", "z")) else raw
    try:
        parsed = datetime.fromisoformat(normalized)
    except ValueError as exc:
        raise ValueError(f"expected an RFC 3339 instant with a timezone offset, got {text!r}") from exc
    if parsed.tzinfo is None:
        raise ValueError(f"instant has no timezone offset: {text!r}")
    return parsed.astimezone(timezone.utc)


def format_instant(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def is_unknown(value):
    return isinstance(value, dict) and isinstance(value.get("unknown"), str) and bool(value["unknown"].strip())


def hours_value(value):
    """Hours as a non-negative float, or None when explicitly unknown; invalid raises."""
    if is_unknown(value):
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError("expected non-negative hours or {\"unknown\": \"reason\"}")
    if value < 0 or value != value or value in (float("inf"), float("-inf")):
        raise ValueError("hours must be a finite non-negative number")
    return float(value)


def _instant_field(record, field, gaps):
    try:
        return parse_instant(record.get(field))
    except ValueError as exc:
        gaps.append(f"{field}: {exc}")
        return None


def _validate_budget(record, gaps):
    budget = record.get("review_budget")
    if not isinstance(budget, dict):
        gaps.append(
            "review_budget: required object with max_reviews, max_cost_micro, "
            "per_review_micro, wait_per_hour_micro"
        )
        return
    for key, minimum in (
        ("max_reviews", 1),
        ("max_cost_micro", 0),
        ("per_review_micro", 0),
        ("wait_per_hour_micro", 0),
    ):
        value = budget.get(key)
        if isinstance(value, bool) or not isinstance(value, int) or value < minimum:
            gaps.append(f"review_budget.{key}: required integer >= {minimum}")


def _validate_effort_estimate(record, gaps):
    estimate = record.get("effort_estimate")
    if not isinstance(estimate, dict):
        gaps.append(
            "effort_estimate: effort is unknown under a hard delivery date; "
            "require owner_estimate_due_at or a bounded probe"
        )
        return
    valid = False
    if estimate.get("owner_estimate_due_at") is not None:
        try:
            parse_instant(estimate["owner_estimate_due_at"])
            valid = True
        except ValueError as exc:
            gaps.append(f"effort_estimate.owner_estimate_due_at: {exc}")
    probe = estimate.get("probe")
    if probe is not None:
        if not isinstance(probe, dict):
            gaps.append("effort_estimate.probe: expected an object")
        else:
            problems = []
            if not isinstance(probe.get("question"), str) or not probe.get("question", "").strip():
                problems.append("question")
            if not isinstance(probe.get("stop_if"), str) or not probe.get("stop_if", "").strip():
                problems.append("stop_if")
            max_hours = probe.get("max_hours")
            if isinstance(max_hours, bool) or not isinstance(max_hours, (int, float)) or max_hours <= 0:
                problems.append("max_hours")
            max_cost = probe.get("max_cost_micro")
            if isinstance(max_cost, bool) or not isinstance(max_cost, int) or max_cost < 0:
                problems.append("max_cost_micro")
            if problems:
                gaps.append("effort_estimate.probe: missing or invalid " + ", ".join(problems))
            else:
                valid = True
    if not valid and estimate.get("owner_estimate_due_at") is None and probe is None:
        gaps.append(
            "effort_estimate: effort is unknown under a hard delivery date; "
            "require owner_estimate_due_at or a bounded probe"
        )


def _validate_commitment(record, gaps, started):
    commitment = record.get("commitment")
    if commitment is None:
        return
    if not isinstance(commitment, dict):
        gaps.append("commitment: expected an object")
        return
    delivery = None
    if commitment.get("delivery_at") is None:
        gaps.append("commitment.delivery_at: required RFC 3339 instant with offset")
    else:
        try:
            delivery = parse_instant(commitment["delivery_at"])
        except ValueError as exc:
            gaps.append(f"commitment.delivery_at: {exc}")
    unknown = []
    known_hours = {}
    for field in EFFORT_FIELDS:
        if field not in commitment:
            gaps.append(f"commitment.{field}: required (hours, or {{\"unknown\": \"reason\"}})")
            unknown.append(field)
            continue
        try:
            hours = hours_value(commitment[field])
        except ValueError as exc:
            gaps.append(f"commitment.{field}: {exc}")
            unknown.append(field)
            continue
        if hours is None:
            unknown.append(field)
        else:
            known_hours[field] = hours
    if unknown:
        _validate_effort_estimate(record, gaps)
    window_start = None
    if commitment.get("window_start_at") is not None:
        try:
            window_start = parse_instant(commitment["window_start_at"])
        except ValueError as exc:
            gaps.append(f"commitment.window_start_at: {exc}")
    if commitment.get("window_end_at") is not None:
        try:
            window_end = parse_instant(commitment["window_end_at"])
            if window_start is not None and window_end <= window_start:
                gaps.append("commitment.window_end_at: must be after window_start_at")
        except ValueError as exc:
            gaps.append(f"commitment.window_end_at: {exc}")
    if not unknown and delivery is not None:
        work = timedelta(hours=sum(known_hours.values()))
        delivery_latest = delivery - work
        latest = delivery_latest
        if window_start is not None:
            latest = min(latest, window_start - work)
        if started is not None and latest <= started:
            gaps.append(
                "latest_start_at: computed from delivery minus effort is not after started_at; "
                "renegotiate the date or shorten the work"
            )


def validate(record):
    """Every gap in a deferral record, named. Empty list means the record can be scheduled."""
    gaps = []
    if not isinstance(record, dict):
        return ["record: expected a JSON object"]
    if record.get("schema") != SCHEMA:
        gaps.append(f"schema: expected {SCHEMA!r}, got {record.get('schema')!r}")
    for field in (
        "id",
        "org",
        "candidate_id",
        "hypothesis_version",
        "owner",
        "waiting_for",
        "trigger",
        "fallback",
        "fallback_executor",
    ):
        value = record.get(field)
        if not isinstance(value, str) or not value.strip():
            gaps.append(f"{field}: required non-empty string")
    parsed = {}
    for field in ("started_at", "next_review_at", "wait_cap_at"):
        moment = _instant_field(record, field, gaps)
        if moment is not None:
            parsed[field] = moment
    cadence = record.get("cadence_days", DEFAULT_CADENCE_DAYS)
    cadence_ok = not (
        isinstance(cadence, bool)
        or not isinstance(cadence, (int, float))
        or not (0 < cadence <= MAX_CADENCE_DAYS)
    )
    if not cadence_ok:
        gaps.append(
            f"cadence_days: must be > 0 and at most {MAX_CADENCE_DAYS} "
            f"(the weekly cadence is the ceiling; an enterprise may shorten it); got {cadence!r}"
        )
    _validate_budget(record, gaps)
    _validate_commitment(record, gaps, parsed.get("started_at"))
    if "started_at" in parsed and "wait_cap_at" in parsed:
        if parsed["wait_cap_at"] <= parsed["started_at"]:
            gaps.append("wait_cap_at: must be after started_at (a wait always has an upper bound)")
    if cadence_ok and "started_at" in parsed and "wait_cap_at" in parsed and not gaps:
        schedule = _schedule(record)
        if "next_review_at" in parsed and parsed["next_review_at"] > schedule["review_bound_at"]:
            gaps.append(
                "next_review_at: "
                f"{format_instant(parsed['next_review_at'])} is later than the planned review bound "
                f"{format_instant(schedule['review_bound_at'])} (earliest of cadence, latest start and wait cap)"
            )
    return gaps


def _schedule(record):
    started = parse_instant(record["started_at"])
    cap = parse_instant(record["wait_cap_at"])
    next_review = parse_instant(record["next_review_at"])
    cadence = float(record.get("cadence_days", DEFAULT_CADENCE_DAYS))
    delivery_latest = None
    window_latest = None
    latest = None
    effort_unknown = []
    commitment = record.get("commitment")
    if isinstance(commitment, dict):
        hours = []
        for field in EFFORT_FIELDS:
            try:
                value = hours_value(commitment.get(field))
            except ValueError:
                value = None
            if value is None:
                effort_unknown.append(field)
            else:
                hours.append(value)
        if not effort_unknown:
            work = timedelta(hours=sum(hours))
            if commitment.get("delivery_at"):
                try:
                    delivery_latest = parse_instant(commitment["delivery_at"]) - work
                except ValueError:
                    delivery_latest = None
            if commitment.get("window_start_at"):
                try:
                    window_latest = parse_instant(commitment["window_start_at"]) - work
                except ValueError:
                    window_latest = None
            candidates = [value for value in (delivery_latest, window_latest) if value is not None]
            latest = min(candidates) if candidates else None
    cadence_first = started + timedelta(days=cadence)
    bounds = [cadence_first, cap]
    if latest is not None:
        bounds.append(latest)
    review_bound = min(bounds)
    wait_limit = min(latest, cap) if latest is not None else cap
    return {
        "started_at": started,
        "delivery_latest_start_at": delivery_latest,
        "window_latest_start_at": window_latest,
        "latest_start_at": latest,
        "wait_cap_at": cap,
        "wait_limit_at": wait_limit,
        "cadence_days": cadence,
        "cadence_first_review_at": cadence_first,
        "review_bound_at": review_bound,
        "planned_review_at": min(next_review, review_bound),
        "effort_unknown": effort_unknown,
    }


def _show_schedule(raw):
    out = {}
    for key, value in raw.items():
        if isinstance(value, datetime):
            out[key] = format_instant(value)
        else:
            out[key] = value
    return out


def schedule(record):
    """The back-scheduled instants for a record: latest start, review bound and planned review."""
    raw = _schedule(record)
    out = _show_schedule(raw)
    effort_estimate = record.get("effort_estimate")
    if raw["effort_unknown"]:
        if isinstance(effort_estimate, dict) and effort_estimate.get("owner_estimate_due_at"):
            out["effort_pending"] = "owner_estimate"
            out["owner_estimate_due_at"] = effort_estimate["owner_estimate_due_at"]
        elif isinstance(effort_estimate, dict) and effort_estimate.get("probe"):
            out["effort_pending"] = "probe"
            probe = effort_estimate["probe"]
            out["probe_max_hours"] = probe.get("max_hours")
            out["probe_max_cost_micro"] = probe.get("max_cost_micro")
        else:
            out["effort_pending"] = "missing"
    else:
        out["effort_pending"] = None
    return out


# States tracked separately from strategic waiting. A manual pause stops the wait cost clock;
# waiting for authorization is still a wait (charged) but its time is kept in its own bucket so
# the three are never collapsed into one number.
TRACKED_STATES = ("manual_pause", "awaiting_authorization")
EXCLUDED_FROM_WAIT_COST = ("manual_pause",)


def spend_micro(record, now):
    """Cumulative waiting and review cost in micro-USD at `now`. Manual pause adds no wait cost."""
    now = parse_instant(now) if isinstance(now, str) else now
    started = parse_instant(record["started_at"])
    active = (now - started).total_seconds()
    excluded = float(record.get("excluded_seconds", 0.0))
    state = record.get("state")
    tracked_at = record.get("tracked_at")
    if state in EXCLUDED_FROM_WAIT_COST and tracked_at:
        excluded += max(0.0, (now - parse_instant(tracked_at)).total_seconds())
    active = max(0.0, active - excluded)
    budget = record["review_budget"]
    wait_cost = active * float(budget["wait_per_hour_micro"]) / 3600.0
    review_cost = int(record.get("reviews_used", 0)) * int(budget["per_review_micro"])
    return int(round(wait_cost)) + review_cost


def state_seconds(record, now):
    """Seconds spent in each tracked non-strategic state (manual_pause, awaiting_authorization)."""
    now = parse_instant(now) if isinstance(now, str) else now
    out = dict(record.get("state_seconds", {}))
    state = record.get("state")
    tracked_at = record.get("tracked_at")
    if state in TRACKED_STATES and tracked_at:
        delta = max(0.0, (now - parse_instant(tracked_at)).total_seconds())
        out[state] = round(float(out.get(state, 0.0)) + delta, 3)
    return out


def can_afford_review(record, now):
    budget = record["review_budget"]
    if int(record.get("reviews_used", 0)) + 1 > int(budget["max_reviews"]):
        return False
    return spend_micro(record, now) + int(budget["per_review_micro"]) <= int(budget["max_cost_micro"])


def _expiry(record, now):
    raw = _schedule(record)
    budget = record["review_budget"]
    reasons = []
    deadlines = []
    if raw["latest_start_at"] is not None and now >= raw["latest_start_at"]:
        reasons.append("latest_start_reached")
        deadlines.append(raw["latest_start_at"])
    if now >= raw["wait_cap_at"]:
        reasons.append("wait_cap_reached")
        deadlines.append(raw["wait_cap_at"])
    spent = spend_micro(record, now)
    max_reviews = int(budget["max_reviews"])
    if int(record.get("reviews_used", 0)) >= max_reviews:
        reasons.append("review_allowance_exhausted")
    elif spent + int(budget["per_review_micro"]) > int(budget["max_cost_micro"]):
        reasons.append("review_budget_exhausted")
    if spent > int(budget["max_cost_micro"]):
        reasons.append("cost_cap_reached")
    earliest = min(deadlines) if deadlines else None
    return raw, reasons, earliest, spent


def status_at(record, now):
    """The state of a deferral at `now`, without modifying it."""
    now = parse_instant(now) if isinstance(now, str) else now
    raw, reasons, earliest, spent = _expiry(record, now)
    state = record.get("state", "strategic_wait")
    if state == "trigger_met":
        return {
            "state": "trigger_met",
            "expired": False,
            "expired_reasons": [],
            "overdue_by_seconds": 0,
            "cost_spent_micro": spent,
            "schedule": schedule(record),
            "next_review_at": format_instant(parse_instant(record["next_review_at"])),
        }
    if state in TERMINAL_STATES:
        late = 0
        if record.get("expired_at"):
            late = max(0, int((now - parse_instant(record["expired_at"])).total_seconds()))
        return {
            "state": state,
            "expired": True,
            "expired_reasons": list(record.get("expired_reasons", [])),
            "overdue_by_seconds": late,
            "cost_spent_micro": spent,
            "schedule": schedule(record),
            "next_review_at": format_instant(parse_instant(record["next_review_at"])),
        }
    expired = bool(reasons)
    overdue_seconds = 0
    if expired:
        anchor = earliest
        if anchor is None and record.get("expired_at"):
            anchor = parse_instant(record["expired_at"])
        if anchor is not None:
            overdue_seconds = max(0, int((now - anchor).total_seconds()))
    if expired:
        effective = "expired_overdue"
    elif state in ("manual_pause", "awaiting_authorization", "trigger_met"):
        effective = state
    elif state == "recheck_due" or now >= raw["planned_review_at"]:
        effective = "recheck_due"
    else:
        effective = "strategic_wait"
    return {
        "state": effective,
        "expired": expired,
        "expired_reasons": reasons,
        "overdue_by_seconds": overdue_seconds,
        "cost_spent_micro": spent,
        "schedule": schedule(record),
        "next_review_at": format_instant(parse_instant(record["next_review_at"])),
    }


def main(argv=None):
    import argparse
    import json

    parser = argparse.ArgumentParser(description="RSI-014 deferral clock: validate and back-schedule a record")
    sub = parser.add_subparsers(dest="command", required=True)

    p_check = sub.add_parser("check", help="Name every gap in a deferral record")
    p_check.add_argument("--record", required=True)
    p_check.add_argument("--now", default="")

    p_schedule = sub.add_parser("schedule", help="Print the back-scheduled instants for a record")
    p_schedule.add_argument("--record", required=True)

    p_status = sub.add_parser("status", help="Print the state of a record at --now")
    p_status.add_argument("--record", required=True)
    p_status.add_argument("--now", required=True)

    args = parser.parse_args(argv)

    def load_record(path):
        with open(path, "r", encoding="utf-8") as handle:
            doc = json.load(handle)
        # A world file carries deferrals; use its single/first deferral for convenience.
        if isinstance(doc, dict) and "deferrals" in doc and "schema" in doc and doc["schema"] == WORLD_SCHEMA:
            doc = doc["deferrals"][0]
        return doc

    record = load_record(args.record)
    if args.command == "check":
        gaps = validate(record)
        print(json.dumps({"ok": not gaps, "gaps": gaps}, indent=2, ensure_ascii=False))
        return 0 if not gaps else 1
    if args.command == "schedule":
        gaps = validate(record)
        if gaps:
            print(json.dumps({"ok": False, "gaps": gaps}, indent=2, ensure_ascii=False))
            return 1
        print(json.dumps({"ok": True, "schedule": schedule(record)}, indent=2, ensure_ascii=False))
        return 0
    if args.command == "status":
        print(json.dumps(status_at(record, args.now), indent=2, ensure_ascii=False))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
