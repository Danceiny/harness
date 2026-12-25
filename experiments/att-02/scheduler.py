"""ATT-02 attention scheduler: decides WHEN a pending human decision is put in front of the human.

It never sends anything, approves anything or answers anything. `plan()` is a pure function of
ATT-01 queue rows, the clock and a policy; it returns what *would* be notified. ATT-01's event and
receipt protocol is reused as it is: the caller records one exact `notified` receipt per item, so
a restart neither repeats a reminder nor loses one.

Policies:
  per_item  (default, the original behaviour) every due reminder is its own notification, at once.
  batch     urgent items (active harm, or a deadline that cannot safely wait) take exactly the
            per_item path; everything else waits for the next decision window and is listed in
            one digest. A digest merges *reminders*, never answers: each item is answered alone.

CLI (read-only except `policy --set` and `policy --rollback`, which write only the given policy file):
  python3 -B scheduler.py plan --state S --now 2026-12-24T09:00:00Z [--policy-file P]
  python3 -B scheduler.py policy --policy-file P [--set per_item|batch | --rollback]
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "att-01"))

import decisions  # noqa: E402

PER_ITEM = "per_item"
BATCH = "batch"
DEFAULT_POLICY = PER_ITEM
CALENDAR_DAY = 1440
RECEIPT_FIELDS = decisions.KEY_FIELDS + ("revision",)

DEFAULT_CONFIG = {
    "budget_per_day": 4,     # the user's attention budget: digests per day for non-urgent items
    "day_minutes": 480,      # length of the day the budget is spread over
    "day_start_minute": 0,   # RFC3339 clocks only: when that day starts, in minutes after 00:00 UTC
    "lead_minutes": 60,      # an item must reach the human at least this long before its deadline
    "reserve_minutes": 10,   # plus this much for every decision queued at or ahead of it
}


def check_config(config):
    merged = dict(DEFAULT_CONFIG, **(config or {}))
    unknown = set(merged) - set(DEFAULT_CONFIG)
    if unknown:
        raise ValueError("unknown scheduler setting: %s" % ", ".join(sorted(unknown)))
    for name, value in merged.items():
        least = 1 if name in ("budget_per_day", "day_minutes") else 0
        if type(value) is not int or value < least:
            raise ValueError("%s must be an integer >= %d, got %r" % (name, least, value))
    if merged["day_minutes"] > CALENDAR_DAY or merged["day_start_minute"] >= CALENDAR_DAY:
        raise ValueError("a day has %d minutes" % CALENDAR_DAY)
    return merged


def minutes(value):
    """A clock value in minutes: a number as it is, an RFC3339 string as epoch minutes, else None."""
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return value if math.isfinite(value) else None
    if isinstance(value, str):
        try:
            parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
        except ValueError:
            return None
        if parsed.tzinfo is None:
            parsed = parsed.replace(tzinfo=timezone.utc)
        return parsed.timestamp() / 60
    return None


def next_window(at, config, calendar=False):
    """The first decision window at or after `at`: start + day*k/budget for k = 1..budget.

    A numeric clock counts working minutes, so one day follows the other. A `calendar` (RFC3339)
    clock runs all night: there the windows come once per 24 hours, or the budget would not hold.
    """
    day, budget = config["day_minutes"], config["budget_per_day"]
    start, cycle = (config["day_start_minute"], CALENDAR_DAY) if calendar else (0, day)
    first = math.floor((at - start) / cycle) - 1 if calendar else max(0, math.floor(at / day) - 1)
    return next(window for turn in range(first, first + 4) for k in range(1, budget + 1)
                for window in [start + turn * cycle - (-k * day // budget)] if window >= at)


def stamp(events, now):
    """Record when each event was observed. Without `at` an item is never held back."""
    return [event if "at" in event else dict(event, at=now) for event in events]


def ingest(state, events, now):
    """Stamp and apply events. A revision that replaces one the human was never told about keeps
    the earlier arrival, so an item that keeps changing cannot be put off window after window."""
    for event in stamp(events, now):
        if event["action"] == "needs_human":
            key = [event[field] for field in decisions.KEY_FIELDS]
            for row in state["pending"]:
                if [row[field] for field in decisions.KEY_FIELDS] == key \
                        and key + [row["revision"]] not in state["notified"]:
                    old, new = minutes(row.get("at")), minutes(event["at"])
                    if old is None or (new is not None and old < new):
                        event = dict(event, at=row.get("at"))   # unreadable stays unreadable: not held
        decisions.apply_events(state, [event])
    return state


def why_now(row, position, now, config, calendar=False):
    """The reason this due row must be notified at once, "window" when its window has come,
    or None while it may wait. Anything that cannot be judged goes out at once."""
    if row.get("active_harm"):
        return "active_harm"
    at = minutes(row.get("at"))
    if at is None or at > now:
        return "unknown_arrival"
    release = next_window(at, config, calendar)
    if now >= release:
        return "window"
    if row.get("deadline") is not None:
        deadline = minutes(row["deadline"])
        if deadline is None:
            return "unreadable_deadline"
        needed = config["lead_minutes"] + config["reserve_minutes"] * position
        if deadline - needed < release:
            return "deadline"
    return None


def plan(rows, now, policy=DEFAULT_POLICY, config=None):
    """What to notify at `now`, given ATT-01 `queue_rows` in queue order. Pure.

    Returns [{"type": "item"|"digest", "reason", "items": [row, ...]}]. Every item keeps its own
    owner, evidence and recommendation; there is no field that answers more than one of them.
    """
    if policy not in (PER_ITEM, BATCH):
        raise ValueError("unknown policy %r" % (policy,))
    config = check_config(config)
    calendar = isinstance(now, str)
    now = minutes(now)
    if now is None:
        raise ValueError("unreadable clock")
    due = [(position, row) for position, row in enumerate(rows, 1) if row["reminder_due"]]
    if policy == PER_ITEM:
        return [{"type": "item", "reason": "per_item", "items": [row]} for _, row in due]
    notices, digest = [], []
    for position, row in due:
        reason = why_now(row, position, now, config, calendar)
        if reason == "window":
            digest.append(row)
        elif reason:
            notices.append({"type": "item", "reason": reason, "items": [row]})
    if digest:
        notices.append({"type": "digest", "reason": "window", "items": digest})
    return notices


def receipts(notices):
    """One exact ATT-01 `notified` receipt per item, for the caller to persist once delivered."""
    return [dict({field: row[field] for field in RECEIPT_FIELDS}, action="notified")
            for notice in notices for row in notice["items"]]


def answer(state, item):
    """The `resolved` event for ONE decision the human answered. Several at once is refused, and so
    is an answer to a revision that is no longer the pending one."""
    if not isinstance(item, dict):
        raise ValueError("answer exactly one decision at a time")
    if any(not isinstance(item.get(field), str) for field in decisions.KEY_FIELDS) \
            or type(item.get("revision")) is not int:
        raise ValueError("an answer names one exact task, kind, scope, request and revision")
    named = [item[field] for field in RECEIPT_FIELDS]
    if not any([row[field] for field in RECEIPT_FIELDS] == named for row in state["pending"]):
        raise ValueError("no pending decision matches this answer")
    return dict(zip(RECEIPT_FIELDS, named), action="resolved")


# --- the switch ---------------------------------------------------------------------------------

def load_policy(path):
    """(policy, config) from the switch file. Missing or unusable means the original policy."""
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
        if data["policy"] not in (PER_ITEM, BATCH):
            raise ValueError(data["policy"])
        return data["policy"], check_config(data.get("config"))
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return DEFAULT_POLICY, dict(DEFAULT_CONFIG)


def save_policy(path, policy):
    _, config = load_policy(path)
    temporary = "%s.tmp-%d" % (path, os.getpid())
    with open(temporary, "w", encoding="utf-8") as handle:
        json.dump({"policy": policy, "config": config}, handle, indent=2, sort_keys=True)
        handle.write("\n")
    os.replace(temporary, path)


def _reads_as_per_item(path):
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
        return isinstance(data, dict) and data.get("policy") == PER_ITEM
    except (OSError, ValueError):
        return False


def rollback(path):
    """One step back to the original policy: `per_item` is written to the switch file.

    A missing switch file already means `per_item` and is left absent. Any other file that does
    not read as `per_item` (including a damaged one) is rewritten as `per_item`, keeping its
    settings when they are valid and the defaults when they are not. Held items are released on
    the next `plan()`.
    """
    if os.path.exists(path) and not _reads_as_per_item(path):
        save_policy(path, PER_ITEM)
    return load_policy(path)[0]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    planner = sub.add_parser("plan", help="print what would be notified now; writes nothing")
    planner.add_argument("--state", required=True, help="ATT-01 state file")
    planner.add_argument("--now", required=True, help="RFC3339 clock, or a number of minutes")
    planner.add_argument("--policy-file")
    switch = sub.add_parser("policy", help="show or set the policy; --rollback is the one step back")
    switch.add_argument("--policy-file", required=True)
    choice = switch.add_mutually_exclusive_group()
    choice.add_argument("--set", choices=(PER_ITEM, BATCH))
    choice.add_argument("--rollback", action="store_true", help="one step back to per_item")
    args = parser.parse_args(argv)
    try:
        if args.command == "policy":
            if args.rollback:
                print(rollback(args.policy_file))
                return 0
            if args.set:
                save_policy(args.policy_file, args.set)
            print(load_policy(args.policy_file)[0])
            return 0
        policy, config = load_policy(args.policy_file) if args.policy_file else (DEFAULT_POLICY, None)
        now = int(args.now) if args.now.isdigit() else args.now
        rows = decisions.queue_rows(decisions.load_state(args.state))
        print(json.dumps({"policy": policy, "notices": plan(rows, now, policy, config)},
                         indent=2, ensure_ascii=False))
        return 0
    except (ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
