"""REC-05 (#423): schedule global work by actual damage and readiness.

Read-only, offline, replayable. An ordered event stream goes in, a plan comes out:

  * a task asks for work (`request`); requests for the same `what` and the same `scope` are one
    unit, however many tasks ask for it — the merge is recorded, and the unit costs one slot;
  * the actual damage of a unit is the harm observed on the tasks it serves and on the tasks
    stuck behind it, never the priority label somebody wrote on the request;
  * ready units are ordered: those that have waited `promote_after` seconds first (earliest
    ready first), then by damage; at most `max_concurrent` run at once;
  * every unit carries its waiting age and the reason it sits where it sits;
  * an event out of order, repeated, or pointing at something the stream never carried is
    rejected and reported — it changes nothing; a hole in the sequence withholds the to-do list.

The core is `decide(events, now=None, policy=None)`: a pure fold over the stream. It reads no
clock, opens no file for writing, starts no process and never calls `harness`: starting a unit is
the host's job. The same events always give the same report, byte for byte.

  python3 -B schedule.py replay [FILE] [--now RFC3339] [--max-concurrent N]
                               [--promote-after SECONDS] [--stale-after SECONDS] [--text]

Standard library only, Python 3.9 or later. The rules are stated in `policy.json`, which is
written before the first run and which a test holds the constants below to.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from collections import deque
from datetime import datetime, timezone

REPORT_SCHEMA = "harness.rec05.plan/v1"
KINDS = ("request", "withdraw", "satisfied", "unsatisfied", "harm", "cleared", "start", "done")
ORIGINS = ("real", "annotated", "synthetic")
RESULTS = ("done", "failed", "aborted")
PRIORITIES = ("P0", "P1", "P2", "P3")
# What a name may be: no colon, no `@`, no `#`, no blank, no `=` or `,` — so a key reads back.
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/-]*\Z")
# What a reference may be: a unit key, or a fact the host names (`merge:web#12`). No blank.
REF = re.compile(r"[A-Za-z0-9][^\s]{0,199}\Z")
MOMENT = re.compile(
    r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,6}))?(Z|[+-]\d{2}:\d{2})\Z"
)

BLOCKED = "blocked"
READY = "ready"
RUNNING = "running"
DONE = "done"
WITHDRAWN = "withdrawn"
ACTIVE = (BLOCKED, READY, RUNNING)

# The frozen policy (policy.json holds the same numbers and the words for them).
POLICY = {
    "max_concurrent": 3,   # units that may run at once
    "promote_after": 14400,  # seconds a ready unit waits before it outranks every later one
    "stale_after": 28800,  # seconds a unit may run before the report flags it (never frees it)
    "harm_min": 1,
    "harm_max": 5,
}

LANE_PROMOTED = "promoted"
LANE_DAMAGE = "damage"
BECAUSE = ("a-promoted", "more-damage", "older", "key-order")


class Rejected(ValueError):
    """An event the stream must not apply: `reason` is the code, `detail` says it in words."""

    def __init__(self, reason, detail):
        super().__init__(detail)
        self.reason = reason
        self.detail = detail


# --- fields ------------------------------------------------------------------------------------


def parse_moment(value, field="at"):
    """An RFC3339 timestamp with a timezone, as a UTC `datetime`."""
    found = MOMENT.match(value) if isinstance(value, str) else None
    if not found:
        raise Rejected(
            "malformed",
            "%s is not an RFC3339 timestamp with a timezone (2026-01-05T09:00:00Z): %r"
            % (field, value),
        )
    text = found.group(1)
    if found.group(2):
        text += "." + found.group(2).ljust(6, "0")  # six digits: what every Python 3 reads
    text += "+00:00" if found.group(3) == "Z" else found.group(3)
    try:
        return datetime.fromisoformat(text).astimezone(timezone.utc)
    except ValueError as error:
        raise Rejected("malformed", "%s is not a real date and time: %r (%s)" % (field, value, error))


def format_moment(moment):
    if moment is None:
        return None
    text = moment.strftime("%Y-%m-%dT%H:%M:%S")
    if moment.microsecond:
        text += ("." + "%06d" % moment.microsecond).rstrip("0")
    return text + "Z"


def make_policy(overrides=None):
    """The frozen policy with the host's overrides on top; anything else is a host error."""
    policy = dict(POLICY)
    if overrides is not None:
        if not isinstance(overrides, dict):
            raise ValueError("the policy must be an object of settings, not %s" % type(overrides).__name__)
        for name, value in overrides.items():
            if name not in POLICY:
                raise ValueError("unknown policy setting %r (known: %s)" % (name, ", ".join(sorted(POLICY))))
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise ValueError("policy setting %s must be a non-negative integer: %r" % (name, value))
            policy[name] = value
    if policy["max_concurrent"] < 1:
        raise ValueError("max_concurrent must be at least 1: nothing could ever be dispatched")
    if policy["harm_min"] < 1 or policy["harm_max"] < policy["harm_min"]:
        raise ValueError("the harm scale must be at least 1 and not inverted")
    return policy


def unit_key(what, scope):
    """The identity of the work: what it is, and every field that says what it is about."""
    return "%s:%s" % (what, ",".join("%s=%s" % pair for pair in sorted(scope.items())))


def read_key(key):
    """A key back into `what` and `scope`: the key is built so that it can be read."""
    what, _, rest = key.partition(":")
    scope = {}
    for field in rest.split(","):
        name, _, value = field.partition("=")
        scope[name] = value
    return what, scope


def _seconds(later, earlier):
    if later is None or earlier is None:
        return 0
    return max(0, int((later - earlier).total_seconds()))


def _span(seconds):
    if seconds < 60:
        return "%ds" % seconds
    if seconds < 3600:
        return "%dm%02ds" % (seconds // 60, seconds % 60)
    if seconds < 86400:
        return "%dh%02dm" % (seconds // 3600, (seconds % 3600) // 60)
    return "%dd%02dh" % (seconds // 86400, (seconds % 86400) // 3600)


# --- the fold ----------------------------------------------------------------------------------


class Engine:
    """The state one ordered stream folds into, and the plan it gives at any moment."""

    def __init__(self, policy=None):
        self.policy = make_policy(policy)
        self.units = {}       # key -> the unit
        self.requests = {}    # (task, key) -> that task's latest request for that work
        self.facts = {}       # ref -> the last thing the host said about it
        self.harm = {}        # task -> the harm in force on it
        self.events = {}      # id -> what was accepted under it
        self.seqs = {}        # accepted seq -> id
        self.seen_seqs = set()  # every seq that arrived as an integer, applied or not
        self.last_seq = None
        self.last_at = None
        self.merges = []
        self.duplicates = []
        self.rejected = []
        self.audit = []
        self.origins = {}

    # -- one event --------------------------------------------------------------------------------

    def feed(self, event):
        known = {"seq": None, "id": None, "kind": None, "at": None, "origin": None}
        effects = []
        reason = detail = None
        try:
            seq, at, ident, kind, origin = self._fields(event, known)
            self._order(seq, at, ident)
            getattr(self, "_apply_" + kind)(event, seq, at, ident, origin, effects)
            self.last_seq, self.last_at = seq, at
            self.events[ident] = {"kind": kind, "seq": seq, "at": at}
            self.seqs[seq] = ident
            self.origins[origin] = self.origins.get(origin, 0) + 1
            self._settle(at, effects)
            outcome = "accepted"
        except Rejected as rejection:
            outcome, reason, detail = "rejected", rejection.reason, rejection.detail
            self.rejected.append({
                "seq": known["seq"],
                "id": known["id"],
                "kind": known["kind"],
                "at": format_moment(known["at"]),
                "reason": reason,
                "detail": detail,
            })
        entry = {
            "seq": known["seq"],
            "id": known["id"],
            "kind": known["kind"],
            "at": format_moment(known["at"]),
            "origin": known["origin"],
            "outcome": outcome,
        }
        if reason is not None:
            entry["reason"] = reason
            entry["detail"] = detail
        else:
            entry["effects"] = effects
        self.audit.append(entry)

    def _fields(self, event, known):
        if not isinstance(event, dict):
            raise Rejected(
                "malformed", "an event must be a JSON object, not %s" % type(event).__name__
            )
        seq = event.get("seq")
        if isinstance(seq, bool) or not isinstance(seq, int):
            raise Rejected("malformed", "seq must be an integer: %r" % (seq,))
        known["seq"] = seq
        self.seen_seqs.add(seq)
        ident = event.get("id")
        if not isinstance(ident, str) or not ident or ident.strip() != ident:
            raise Rejected(
                "malformed", "id must be a non-empty string without blanks around it: %r" % (ident,)
            )
        known["id"] = ident
        kind = event.get("kind")
        known["kind"] = kind if isinstance(kind, str) else None
        if kind not in KINDS:
            raise Rejected("malformed", "kind must be one of %s: %r" % (", ".join(KINDS), kind))
        known["at"] = parse_moment(event.get("at"))
        origin = event.get("origin", "unspecified")
        if not isinstance(origin, str) or origin not in ORIGINS + ("unspecified",):
            raise Rejected(
                "malformed", "origin must be one of %s: %r" % (", ".join(ORIGINS), origin)
            )
        known["origin"] = origin
        return seq, known["at"], ident, kind, origin

    def _order(self, seq, at, ident):
        if seq in self.seqs:
            earlier = self.seqs[seq]
            raise Rejected(
                "duplicate-seq",
                "seq %d was already accepted as event %s (%s)"
                % (seq, earlier, "the same event again" if earlier == ident else "a different event"),
            )
        if ident in self.events:
            raise Rejected(
                "duplicate-id",
                "id %s was already accepted at seq %d" % (ident, self.events[ident]["seq"]),
            )
        if self.last_seq is not None and seq < self.last_seq:
            raise Rejected(
                "seq-regression",
                "seq %d is before the last accepted seq %d" % (seq, self.last_seq),
            )
        if self.last_at is not None and at < self.last_at:
            raise Rejected(
                "time-regression",
                "at %s is before the last accepted event at %s"
                % (format_moment(at), format_moment(self.last_at)),
            )

    # -- applying an event ------------------------------------------------------------------------

    def _name(self, event, field):
        value = event.get(field)
        if not isinstance(value, str) or not NAME.match(value):
            raise Rejected(
                "malformed",
                "%s must be a name of letters, digits, dot, slash, dash or underscore: %r"
                % (field, value),
            )
        return value

    def _ref(self, event, field):
        value = event.get(field)
        if not isinstance(value, str) or not REF.match(value):
            raise Rejected(
                "malformed", "%s must be a reference without blanks: %r" % (field, value)
            )
        return value

    def _scope(self, event):
        scope = event.get("scope")
        if not isinstance(scope, dict) or not scope:
            raise Rejected(
                "malformed",
                "scope must be an object naming at least one field of what the work is about: %r"
                % (scope,),
            )
        for name, value in scope.items():
            if not isinstance(name, str) or not NAME.match(name):
                raise Rejected("malformed", "a scope field name is not a name: %r" % (name,))
            if not isinstance(value, str) or not NAME.match(value):
                raise Rejected("malformed", "the value of scope field %s is not a name: %r" % (name, value))
        return dict(scope)

    def _requires(self, event):
        requires = event.get("requires", [])
        if not isinstance(requires, list):
            raise Rejected("malformed", "requires must be a list of references: %r" % (requires,))
        found = []
        for ref in requires:
            if not isinstance(ref, str) or not REF.match(ref):
                raise Rejected("malformed", "a prerequisite is not a reference: %r" % (ref,))
            if ref in found:
                raise Rejected("malformed", "requires lists %s twice" % ref)
            found.append(ref)
        return tuple(sorted(found))

    def _active(self, unit):
        return [request for request in unit["requests"] if request["status"] == "active"]

    def _union(self, unit):
        requires = set()
        for request in self._active(unit):
            requires.update(request["requires"])
        unit["requires"] = requires

    def _new_unit(self, key, what, scope, at):
        return {
            "key": key,
            "what": what,
            "scope": scope,
            "requires": set(),
            "requests": [],
            "state": BLOCKED,
            "state_since": at,
            "ready_since": None,
            "started_at": None,
            "started_by": None,
            "started_over_limit": False,
            "finished_at": None,
            "result": None,
            "attempt": 0,
            "failures": 0,
            "orphaned": False,
            "starts": [],       # every start: when, and the wait it ended
        }

    def _apply_request(self, event, seq, at, ident, origin, effects):
        task = self._name(event, "task")
        what = self._name(event, "what")
        scope = self._scope(event)
        key = unit_key(what, scope)
        requires = self._requires(event)
        priority = event.get("priority", "unspecified")
        if not isinstance(priority, str) or priority not in PRIORITIES + ("unspecified",):
            raise Rejected(
                "malformed", "priority must be one of %s: %r" % (", ".join(PRIORITIES), priority)
            )
        previous = self.requests.get((task, key))
        if previous is not None and previous["status"] == "active":
            if previous["requires"] != requires:
                raise Rejected(
                    "conflict",
                    "%s already requests %s with other prerequisites (%s); withdraw it first"
                    % (task, key, ", ".join(previous["requires"]) or "none"),
                )
            self.duplicates.append({
                "key": key,
                "event": ident,
                "task": task,
                "seq": seq,
                "at": format_moment(at),
                "label": priority,
                "kept_label": previous["priority"],
            })
            effects.append({
                "effect": "requested-again", "key": key, "task": task,
                "relabeled": priority != previous["priority"],
            })
            return
        unit = self.units.get(key)
        created = unit is None
        if created:
            unit = self._new_unit(key, what, scope, at)
            self.units[key] = unit
        reopened = unit["state"] == DONE
        if reopened:
            unit["state"] = BLOCKED
            unit["state_since"] = at
            unit["ready_since"] = None
            unit["finished_at"] = None
            unit["result"] = None
        elif unit["state"] == WITHDRAWN:
            unit["state"] = BLOCKED
            unit["state_since"] = at
            unit["ready_since"] = None
        record = {
            "event": ident, "task": task, "key": key, "requires": requires, "priority": priority,
            "seq": seq, "at": at, "status": "active", "origin": origin,
        }
        unit["requests"].append(record)
        self.requests[(task, key)] = record
        self._union(unit)
        unit["orphaned"] = False  # somebody wants it again: a running unit is no longer orphaned
        others = sorted(request["task"] for request in self._active(unit) if request is not record)
        effects.append({
            "effect": "requested", "key": key, "task": task, "created": created,
            "reopened": reopened, "merged_with": others,
        })
        if others:
            self.merges.append({
                "key": key,
                "event": ident,
                "task": task,
                "seq": seq,
                "at": format_moment(at),
                "with": others,
                "tasks": len(others) + 1,
            })

    def _apply_withdraw(self, event, seq, at, ident, origin, effects):
        task = self._name(event, "task")
        what = self._name(event, "what")
        scope = self._scope(event)
        key = unit_key(what, scope)
        record = self.requests.get((task, key))
        if record is None:
            raise Rejected("missing-reference", "%s never requested %s" % (task, key))
        if record["status"] == "withdrawn":
            raise Rejected("conflict", "%s already withdrew its request for %s" % (task, key))
        if record["status"] == "served":
            raise Rejected("conflict", "%s was already served by the finished unit %s" % (task, key))
        record["status"] = "withdrawn"
        record["withdrawn_at"] = format_moment(at)
        record["withdrawn_by"] = ident
        unit = self.units[key]
        self._union(unit)
        left = self._active(unit)
        effects.append({"effect": "withdrawn", "key": key, "task": task, "left": len(left)})
        if left:
            return
        if unit["state"] == RUNNING:
            unit["orphaned"] = True
            effects.append({"effect": "orphaned", "key": key})
            return
        unit["state"] = WITHDRAWN
        unit["state_since"] = at
        unit["ready_since"] = None
        effects.append({"effect": "unit-withdrawn", "key": key})

    def _apply_satisfied(self, event, seq, at, ident, origin, effects):
        self._fact(event, seq, at, ident, True, effects)

    def _apply_unsatisfied(self, event, seq, at, ident, origin, effects):
        self._fact(event, seq, at, ident, False, effects)

    def _fact(self, event, seq, at, ident, satisfied, effects):
        ref = self._ref(event, "ref")
        was = self._satisfied(ref)
        self.facts[ref] = {"satisfied": satisfied, "seq": seq, "at": at, "event": ident}
        effects.append({
            "effect": "satisfied" if satisfied else "unsatisfied", "ref": ref, "changed": was != satisfied,
        })

    def _apply_harm(self, event, seq, at, ident, origin, effects):
        task = self._name(event, "task")
        severity = event.get("severity")
        low, high = self.policy["harm_min"], self.policy["harm_max"]
        if isinstance(severity, bool) or not isinstance(severity, int) or not low <= severity <= high:
            raise Rejected(
                "malformed", "severity must be an integer from %d to %d: %r" % (low, high, severity)
            )
        evidence = event.get("evidence")
        if evidence is not None and (
            not isinstance(evidence, str) or not evidence or evidence.strip() != evidence
            or len(evidence) > 200 or "\n" in evidence or "\r" in evidence
        ):
            raise Rejected(
                "malformed", "evidence must be a short single-line string: %r" % (evidence,)
            )
        previous = self.harm.get(task)
        self.harm[task] = {"severity": severity, "seq": seq, "at": at, "event": ident, "evidence": evidence}
        effects.append({
            "effect": "harm", "task": task, "severity": severity,
            "was": previous["severity"] if previous else 0,
        })

    def _apply_cleared(self, event, seq, at, ident, origin, effects):
        task = self._name(event, "task")
        previous = self.harm.pop(task, None)
        effects.append({
            "effect": "cleared", "task": task, "was": previous["severity"] if previous else 0,
        })

    def _apply_start(self, event, seq, at, ident, origin, effects):
        key = self._ref(event, "key")
        unit = self.units.get(key)
        if unit is None:
            raise Rejected("missing-reference", "no request asks for %s" % key)
        if unit["state"] != READY:
            raise Rejected("conflict", "%s is %s, not ready" % (key, unit["state"]))
        running = sum(1 for other in self.units.values() if other["state"] == RUNNING)
        waited_since = unit["ready_since"]  # the wait this start ends, kept after the unit leaves `ready`
        unit["state"] = RUNNING
        unit["state_since"] = at
        unit["ready_since"] = None
        unit["started_at"] = at
        unit["started_by"] = ident
        unit["attempt"] += 1
        unit["orphaned"] = False
        unit["started_over_limit"] = running + 1 > self.policy["max_concurrent"]
        unit["starts"].append({
            "seq": seq, "at": at, "ready_since": waited_since, "event": ident,
            "over_limit": unit["started_over_limit"],
        })
        effects.append({
            "effect": "started", "key": key, "running": running + 1,
            "over_limit": unit["started_over_limit"],
        })

    def _apply_done(self, event, seq, at, ident, origin, effects):
        key = self._ref(event, "key")
        result = event.get("result", "done")
        if not isinstance(result, str) or result not in RESULTS:
            raise Rejected("malformed", "result must be one of %s: %r" % (", ".join(RESULTS), result))
        unit = self.units.get(key)
        if unit is None:
            raise Rejected("missing-reference", "no request asks for %s" % key)
        if unit["state"] != RUNNING:
            raise Rejected("conflict", "%s is %s, not running" % (key, unit["state"]))
        unit["finished_at"] = at
        unit["result"] = result
        unit["orphaned"] = False
        if result == "done":
            for request in self._active(unit):
                request["status"] = "served"
                request["served_at"] = format_moment(at)
            unit["state"] = DONE
            unit["state_since"] = at
            effects.append({"effect": "finished", "key": key, "result": result, "back": DONE})
            return
        unit["failures"] += 1
        if self._active(unit):
            unit["state"] = BLOCKED  # settled below: ready again at once if nothing blocks it
            back = READY
        else:
            unit["state"] = WITHDRAWN
            back = WITHDRAWN
        unit["state_since"] = at
        unit["ready_since"] = None
        effects.append({"effect": "finished", "key": key, "result": result, "back": back})

    def _satisfied(self, ref):
        return self.facts.get(ref, {}).get("satisfied", False)

    def _settle(self, at, effects):
        """Every unit that is neither running, done nor withdrawn is ready, or says what it waits for."""
        for key in sorted(self.units):
            unit = self.units[key]
            if unit["state"] not in (BLOCKED, READY):
                continue
            missing = [ref for ref in sorted(unit["requires"]) if not self._satisfied(ref)]
            if missing:
                if unit["state"] != BLOCKED:
                    unit["state"] = BLOCKED
                    unit["state_since"] = at
                    unit["ready_since"] = None
                    effects.append({"effect": "blocked", "key": key, "waiting_for": missing})
            elif unit["state"] != READY:
                unit["state"] = READY
                unit["state_since"] = at
                unit["ready_since"] = at
                effects.append({"effect": "ready", "key": key})

    # -- deciding ---------------------------------------------------------------------------------

    def _edges(self):
        """Who blocks whom: `blocker -> [blocked]`, over the units that are still wanted."""
        active = {key for key, unit in self.units.items() if unit["state"] in ACTIVE}
        edges = {}
        for key in sorted(active):
            for ref in sorted(self.units[key]["requires"]):
                if self._satisfied(ref) or ref not in active:
                    continue
                edges.setdefault(ref, []).append(key)
        return edges

    def _reach(self, key, edges):
        """Everything `key` blocks, directly or through other units; and the cycle back to it."""
        seen = {key: (None, 0)}  # unit -> (the unit that reached it, how many steps away)
        queue = deque([key])
        cycle = None
        while queue:
            node = queue.popleft()
            for nxt in sorted(edges.get(node, ())):
                if nxt == key:
                    if cycle is None:
                        path = []
                        walk = node
                        while walk is not None:
                            path.append(walk)
                            walk = seen[walk][0]
                        cycle = list(reversed(path)) + [key]
                    continue
                if nxt in seen:
                    continue
                seen[nxt] = (node, seen[node][1] + 1)
                queue.append(nxt)
        return seen, cycle

    def _damage(self, unit, seen, detail=True):
        """The harm in force on the tasks this unit serves, and on the tasks stuck behind it.
        `detail` is for the rows: without it only the three sums are worked out."""
        requesters = sorted(request["task"] for request in self._active(unit))
        counted = set(requesters)
        direct = inherited = 0
        sources = []
        unharmed = []
        for task in requesters:
            harm = self.harm.get(task)
            if harm is None:
                unharmed.append(task)
                continue
            direct += harm["severity"]
            if detail:
                sources.append({
                    "task": task, "severity": harm["severity"], "role": "requester",
                    "at": format_moment(harm["at"]), "evidence": harm["evidence"],
                })
        for node in sorted(seen, key=lambda other: (seen[other][1], other)):
            if node == unit["key"]:
                continue
            for task in sorted(request["task"] for request in self._active(self.units[node])):
                if task in counted:
                    continue  # a task that asked for this unit is counted once, as a requester
                counted.add(task)
                harm = self.harm.get(task)
                if harm is None:
                    unharmed.append(task)
                    continue
                inherited += harm["severity"]
                if detail:
                    sources.append({
                        "task": task, "severity": harm["severity"], "role": "blocked-behind",
                        "unit": node, "blocked_by": seen[node][0], "depth": seen[node][1],
                        "at": format_moment(harm["at"]), "evidence": harm["evidence"],
                    })
        return {
            "total": direct + inherited,
            "direct": direct,
            "inherited": inherited,
            "sources": sources,
            "no_harm": sorted(unharmed),
        }

    def _gaps(self):
        ordered = sorted(self.seen_seqs)
        return [
            {"after": before, "before": after}
            for before, after in zip(ordered, ordered[1:])
            if after - before > 1
        ]

    def _ranking(self, as_of, detail=True):
        """What the plan and the to-do list both need: the damage of every unit, the cycles, the
        units that run, the ready units in the order they are dispatched in, and the holes."""
        edges = self._edges()
        damage = {}
        cycles = {}
        for key in sorted(self.units):
            if self.units[key]["state"] in ACTIVE:
                seen, cycles[key] = self._reach(key, edges)
            else:
                seen, cycles[key] = {key: (None, 0)}, None
            damage[key] = self._damage(self.units[key], seen, detail)
        running = sorted(
            (unit for unit in self.units.values() if unit["state"] == RUNNING),
            key=lambda unit: (unit["started_at"], unit["key"]),
        )
        ranked = sorted(
            (unit for unit in self.units.values() if unit["state"] == READY),
            key=lambda unit: self._rank(unit, damage[unit["key"]]["total"], as_of),
        )
        return damage, cycles, running, ranked, self._gaps()

    def todo(self, now=None):
        """The to-do list without the prose, for a host that asks after every event: what runs,
        what to start now (damage, lane, wait), what waits for a slot. Same rules, same clock."""
        as_of = parse_moment(now, "now") if now is not None else self.last_at
        damage, _, running, ranked, gaps = self._ranking(as_of, detail=False)
        free = max(0, self.policy["max_concurrent"] - len(running))
        dispatch = [] if gaps else ranked[:free]
        return {
            "as_of": format_moment(as_of),
            "withheld": bool(gaps),
            "running": [unit["key"] for unit in running],
            "dispatch": [
                {
                    "key": unit["key"],
                    "damage": damage[unit["key"]]["total"],
                    "lane": self._lane(unit, as_of),
                    "waiting": _seconds(as_of, unit["ready_since"]),
                }
                for unit in dispatch
            ],
            "deferred": [unit["key"] for unit in ranked[len(dispatch):]],
            "over_limit": len(running) > self.policy["max_concurrent"],
        }

    def plan(self, now=None):
        """The whole plan at a fixed moment: `now`, or the last accepted event. Never the wall clock."""
        as_of = parse_moment(now, "now") if now is not None else self.last_at
        policy = self.policy
        damage, cycles, running, ranked, gaps = self._ranking(as_of)
        withheld = bool(gaps)
        over_limit = len(running) > policy["max_concurrent"]
        free = max(0, policy["max_concurrent"] - len(running))
        dispatch = [] if withheld else ranked[:free]
        dispatched = {unit["key"] for unit in dispatch}
        holders = "、".join(unit["key"] for unit in running)
        ahead_keys = "、".join(unit["key"] for unit in dispatch)

        views = {}
        for unit in running:
            views[unit["key"]] = self._view_running(unit, as_of, damage[unit["key"]])
        for index, unit in enumerate(ranked):
            ahead = ranked[index - 1] if index > 0 else None
            behind = ranked[index + 1] if index + 1 < len(ranked) else None
            decision = "withheld" if withheld else ("dispatch" if unit["key"] in dispatched else "defer")
            views[unit["key"]] = self._view_ready(
                unit, as_of, damage[unit["key"]], index + 1, len(ranked), ahead, behind, decision,
                damage, free, ahead_keys, holders, gaps, over_limit,
            )
        blocked = sorted(
            (unit for unit in self.units.values() if unit["state"] == BLOCKED),
            key=lambda unit: (-damage[unit["key"]]["total"], unit["state_since"], unit["key"]),
        )
        for unit in blocked:
            views[unit["key"]] = self._view_blocked(unit, as_of, damage[unit["key"]], cycles[unit["key"]])
        finished = sorted(
            (unit for unit in self.units.values() if unit["state"] == DONE),
            key=lambda unit: (unit["finished_at"], unit["key"]),
        )
        for unit in finished:
            views[unit["key"]] = self._view_closed(unit, as_of, damage[unit["key"]], "done")
        withdrawn = sorted(
            (unit for unit in self.units.values() if unit["state"] == WITHDRAWN),
            key=lambda unit: unit["key"],
        )
        for unit in withdrawn:
            views[unit["key"]] = self._view_closed(unit, as_of, damage[unit["key"]], "withdrawn")

        order = [unit["key"] for unit in running] + [unit["key"] for unit in ranked] + \
            [unit["key"] for unit in blocked] + [unit["key"] for unit in finished] + \
            [unit["key"] for unit in withdrawn]
        accepted = sum(1 for entry in self.audit if entry["outcome"] == "accepted")
        states = {state: sum(1 for unit in self.units.values() if unit["state"] == state)
                  for state in (READY, BLOCKED, RUNNING, DONE, WITHDRAWN)}
        return {
            "schema": REPORT_SCHEMA,
            "as_of": format_moment(as_of),
            "policy": dict(policy),
            "withheld": withheld,
            "gaps": gaps,
            "counts": {
                "events": len(self.audit),
                "accepted": accepted,
                "rejected": len(self.rejected),
                "units": len(self.units),
                "ready": states[READY],
                "blocked": states[BLOCKED],
                "running": states[RUNNING],
                "done": states[DONE],
                "withdrawn": states[WITHDRAWN],
                "merged": len(self.merges),
                "duplicates": len(self.duplicates),
                "dispatch": len(dispatch),
                "deferred": len(ranked) - len(dispatch),
            },
            "origins": dict(sorted(self.origins.items())),
            "dispatch": [
                {
                    "key": unit["key"],
                    "rank": views[unit["key"]]["rank"],
                    "lane": views[unit["key"]]["lane"],
                    "damage": damage[unit["key"]]["total"],
                    "waiting": views[unit["key"]]["waiting"],
                    "why": views[unit["key"]]["reasons"],
                }
                for unit in dispatch
            ],
            "deferred": [unit["key"] for unit in ranked if unit["key"] not in dispatched],
            "running": [unit["key"] for unit in running],
            "over_limit": over_limit,
            "units": [views[key] for key in order],
            "merges": list(self.merges),
            "duplicates": list(self.duplicates),
            "rejected": list(self.rejected),
            "audit": list(self.audit),
        }

    def _lane(self, unit, as_of):
        return LANE_PROMOTED if _seconds(as_of, unit["ready_since"]) >= self.policy["promote_after"] \
            else LANE_DAMAGE

    def _rank(self, unit, total, as_of):
        if self._lane(unit, as_of) == LANE_PROMOTED:
            return (0, unit["ready_since"], unit["key"])
        return (1, -total, unit["ready_since"], unit["key"])

    def _because(self, ahead, behind, damage, as_of):
        """Why `ahead` is dispatched before `behind`; both are ready at `as_of`."""
        lane_ahead = self._lane(ahead, as_of)
        lane_behind = self._lane(behind, as_of)
        if lane_ahead != lane_behind:
            return "a-promoted"  # only a promoted unit can be ahead of a unit that is not promoted
        if lane_ahead == LANE_PROMOTED:
            return "older" if ahead["ready_since"] != behind["ready_since"] else "key-order"
        if damage[ahead["key"]]["total"] != damage[behind["key"]]["total"]:
            return "more-damage"
        if ahead["ready_since"] != behind["ready_since"]:
            return "older"
        return "key-order"

    # -- the report's rows ------------------------------------------------------------------------

    def _base(self, unit, as_of, harm):
        return {
            "key": unit["key"],
            "what": unit["what"],
            "scope": dict(sorted(unit["scope"].items())),
            "state": unit["state"],
            "state_since": format_moment(unit["state_since"]),
            "state_for": _seconds(as_of, unit["state_since"]),
            "tasks": sorted(request["task"] for request in self._active(unit)),
            "requests": [
                {
                    "event": request["event"],
                    "task": request["task"],
                    "status": request["status"],
                    "priority": request["priority"],
                    "requires": list(request["requires"]),
                    "seq": request["seq"],
                    "at": format_moment(request["at"]),
                }
                for request in unit["requests"]
            ],
            "requires": sorted(unit["requires"]),
            "attempt": unit["attempt"],
            "failures": unit["failures"],
            "damage": harm,
            "starts": [
                {
                    "seq": start["seq"],
                    "at": format_moment(start["at"]),
                    "ready_since": format_moment(start["ready_since"]),
                    "over_limit": start["over_limit"],
                }
                for start in unit["starts"]
            ],
        }

    def _first_start(self, unit):
        start = unit["starts"][0] if unit["starts"] else None
        return format_moment(start["at"]) if start else None

    def _harm_text(self, harm):
        if not harm["total"]:
            return "实际损害 0：相关的 %d 个任务都没有在承受的损害" % len(harm["no_harm"])
        parts = []
        for role, label in (("requester", "直接"), ("blocked-behind", "继承")):
            items = [source for source in harm["sources"] if source["role"] == role]
            if not items:
                continue
            words = []
            for source in items:
                behind = ""
                if role == "blocked-behind":
                    behind = " 被本单元卡住" if source["depth"] == 1 else " 被 %s 卡住" % source["blocked_by"]
                words.append("%s:%d%s" % (source["task"], source["severity"], behind))
            parts.append("%s %d（%s）" % (label, sum(source["severity"] for source in items), "、".join(words)))
        return "实际损害 %d = %s" % (harm["total"], " + ".join(parts))

    def _view_ready(self, unit, as_of, harm, rank, ready_count, ahead, behind, decision,
                    damage, free, ahead_keys, holders, gaps, over_limit):
        view = self._base(unit, as_of, harm)
        waiting = _seconds(as_of, unit["ready_since"])
        view["ready_since"] = format_moment(unit["ready_since"])
        view["waiting"] = waiting
        view["lane"] = self._lane(unit, as_of)
        view["rank"] = rank
        view["decision"] = decision
        view["first_started_at"] = self._first_start(unit)
        view["ahead"] = None
        view["behind"] = None
        promote = _span(self.policy["promote_after"])
        reasons = [
            "就绪于 %s，已等待 %s" % (format_moment(unit["ready_since"]), _span(waiting)),
            self._harm_text(harm),
            ("排序依据：已提升（等待 ≥ %s），提升后按就绪先后" % promote)
            if view["lane"] == LANE_PROMOTED else "排序依据：实际损害从大到小，同损害按就绪先后",
            "就绪单元中排第 %d（共 %d）" % (rank, ready_count),
        ]
        if ahead is not None:
            because = self._because(ahead, unit, damage, as_of)
            view["ahead"] = {"key": ahead["key"], "because": because}
            reasons.append("排在 %s 之后：%s"
                           % (ahead["key"], self._because_text(because, ahead, unit, damage, promote, False)))
        if behind is not None:
            because = self._because(unit, behind, damage, as_of)
            view["behind"] = {"key": behind["key"], "because": because}
            reasons.append("排在 %s 之前：%s"
                           % (behind["key"], self._because_text(because, unit, behind, damage, promote, True)))
        if decision == "dispatch":
            reasons.append("派发：占 %d 个空闲槽位中的第 %d 个" % (free, rank))
        elif decision == "defer":
            if over_limit:
                reasons.append("暂缓：运行中的单元已超出上限 %d（%s）" % (self.policy["max_concurrent"], holders))
            elif free == 0:
                reasons.append("暂缓：%d 个槽位都在运行（%s）" % (self.policy["max_concurrent"], holders))
            else:
                reasons.append("暂缓：%d 个空闲槽位给了排在前面的 %s" % (free, ahead_keys))
        else:
            reasons.append(
                "不派发：序列有缺口（%s），可能漏了事件，整份待办不给出"
                % "、".join("%d→%d" % (gap["after"], gap["before"]) for gap in gaps)
            )
        view["reasons"] = reasons
        return view

    def _because_text(self, because, ahead, behind, damage, promote, speaking_as_ahead):
        """The reason `ahead` is before `behind`, from the side of the unit that carries the line."""
        if because == "a-promoted":
            return ("我已提升（等待 ≥ %s），对方还没有" % promote) if speaking_as_ahead \
                else ("对方已提升（等待 ≥ %s），我还没有" % promote)
        if because == "more-damage":
            return ("我的实际损害更大（%d > %d）" if speaking_as_ahead else "对方的实际损害更大（%d > %d）") \
                % (damage[ahead["key"]]["total"], damage[behind["key"]]["total"])
        if because == "older":
            return "同一档，我就绪更早" if speaking_as_ahead else "同一档，对方就绪更早"
        return "完全相同，按键名"

    def _view_blocked(self, unit, as_of, harm, cycle):
        view = self._base(unit, as_of, harm)
        view["cycle"] = cycle
        view["decision"] = "blocked"
        view["waiting_for"] = []
        reasons = ["阻塞于 %s，已阻塞 %s" % (format_moment(unit["state_since"]), _span(view["state_for"])),
                   self._harm_text(harm)]
        for ref in sorted(unit["requires"]):
            if self._satisfied(ref):
                continue
            blocker = self.units.get(ref)
            if blocker is None or blocker["state"] not in ACTIVE:
                view["waiting_for"].append({"ref": ref, "by": "fact", "unit": None})
                reasons.append("等待 %s：没有请求产出它，宿主还没有报告它成立" % ref)
                continue
            view["waiting_for"].append({"ref": ref, "by": "unit", "unit": ref})
            if blocker["state"] == RUNNING:
                reasons.append("等待 %s：产出它的单元正在运行" % ref)
            elif blocker["state"] == BLOCKED:
                reasons.append("等待 %s：产出它的单元自己也被阻塞" % ref)
            else:
                reasons.append("等待 %s：产出它的单元已就绪，排在待办里" % ref)
        if cycle:
            reasons.append("死锁：%s 互相等待，环上的单元谁都不会就绪" % " → ".join(cycle))
        view["reasons"] = reasons
        return view

    def _view_running(self, unit, as_of, harm):
        view = self._base(unit, as_of, harm)
        view["decision"] = "running"
        view["started_at"] = format_moment(unit["started_at"])
        view["first_started_at"] = self._first_start(unit)
        view["running_for"] = _seconds(as_of, unit["started_at"])
        view["orphaned"] = unit["orphaned"]
        view["stale"] = view["running_for"] >= self.policy["stale_after"]
        view["over_limit"] = unit["started_over_limit"]
        reasons = ["运行中：自 %s 起已运行 %s（第 %d 次启动）"
                   % (format_moment(unit["started_at"]), _span(view["running_for"]), unit["attempt"]),
                   self._harm_text(harm)]
        if view["orphaned"]:
            reasons.append("已没有任务需要它：宿主应中止它并报告 done，否则槽位一直被占")
        if view["stale"]:
            reasons.append("运行超过 %s：宿主应核查它是否还在推进（这里不会自动释放槽位）"
                           % _span(self.policy["stale_after"]))
        if unit["started_over_limit"]:
            reasons.append("启动时已超出并发上限 %d" % self.policy["max_concurrent"])
        view["reasons"] = reasons
        return view

    def _view_closed(self, unit, as_of, harm, decision):
        view = self._base(unit, as_of, harm)
        view["decision"] = decision
        view["started_at"] = format_moment(unit["started_at"])
        view["first_started_at"] = self._first_start(unit)
        view["finished_at"] = format_moment(unit["finished_at"])
        view["result"] = unit["result"]
        if decision == "done":
            reasons = ["已完成于 %s（结果 %s，第 %d 次启动）"
                       % (format_moment(unit["finished_at"]), unit["result"], unit["attempt"])]
        else:
            reasons = ["已撤回于 %s：没有任务再需要它" % format_moment(unit["state_since"])]
        if unit["failures"]:
            reasons.append("此前有 %d 次未完成（failed 或 aborted）" % unit["failures"])
        view["reasons"] = reasons
        return view


def decide(events, now=None, policy=None):
    """Fold an ordered stream into a plan. Reads no clock; `now` is the fixed one, if given."""
    engine = Engine(policy)
    for event in events:
        engine.feed(event)
    return engine.plan(now)


# --- input and output ---------------------------------------------------------------------------


def load_events(text):
    """Events from a JSON array, an object with an `events` list, one event object, or JSON Lines."""
    text = text.strip()
    if not text:
        return []
    try:
        parsed = json.loads(text)
    except ValueError:
        events = []
        for number, line in enumerate(text.splitlines(), 1):
            line = line.strip()
            if not line:
                continue
            try:
                events.append(json.loads(line))
            except ValueError as error:
                raise ValueError("line %d is not JSON: %s" % (number, error))
        return events
    if isinstance(parsed, dict):
        if "events" in parsed:
            if not isinstance(parsed["events"], list):
                raise ValueError("events must be a list")
            return parsed["events"]
        return [parsed]
    if isinstance(parsed, list):
        return parsed
    raise ValueError("events must be a JSON array, an object with events, or JSON Lines")


def dump(report):
    return json.dumps(report, indent=2, ensure_ascii=False)


def render(report):
    """The plan as a page a person can read."""
    policy = report["policy"]
    lines = [
        "REC-05 %s · as of %s" % (report["schema"], report["as_of"] or "no accepted event"),
        "policy: at most %d running · promote after %s · harm %d–%d"
        % (policy["max_concurrent"], _span(policy["promote_after"]), policy["harm_min"], policy["harm_max"]),
        "events %d · accepted %d · rejected %d · units %d (ready %d, blocked %d, running %d, done %d, "
        "withdrawn %d) · merged %d · repeated %d"
        % (
            report["counts"]["events"], report["counts"]["accepted"], report["counts"]["rejected"],
            report["counts"]["units"], report["counts"]["ready"], report["counts"]["blocked"],
            report["counts"]["running"], report["counts"]["done"], report["counts"]["withdrawn"],
            report["counts"]["merged"], report["counts"]["duplicates"],
        ),
    ]
    if report["withheld"]:
        lines.append("WITHHELD: a hole in the sequence (%s); nothing is dispatched"
                     % ", ".join("%d→%d" % (gap["after"], gap["before"]) for gap in report["gaps"]))
    lines.append("dispatch now: %d" % len(report["dispatch"]))
    for entry in report["dispatch"]:
        lines.append("  %d. %s  [%s · damage %d · waiting %s]"
                     % (entry["rank"], entry["key"], entry["lane"], entry["damage"], _span(entry["waiting"])))
        for reason in entry["why"]:
            lines.append("       %s" % reason)
    lines.append("deferred: %d" % len(report["deferred"]))
    for key in report["deferred"]:
        unit = next(unit for unit in report["units"] if unit["key"] == key)
        lines.append("  %d. %s  [%s · damage %d · waiting %s]"
                     % (unit["rank"], key, unit["lane"], unit["damage"]["total"], _span(unit["waiting"])))
        lines.append("       %s" % unit["reasons"][-1])
    lines.append("running: %d%s" % (len(report["running"]), "  (OVER LIMIT)" if report["over_limit"] else ""))
    for key in report["running"]:
        unit = next(unit for unit in report["units"] if unit["key"] == key)
        lines.append("  %s  [damage %d · running %s]" % (key, unit["damage"]["total"], _span(unit["running_for"])))
        for reason in unit["reasons"][2:]:
            lines.append("       %s" % reason)
    blocked = [unit for unit in report["units"] if unit["decision"] == "blocked"]
    lines.append("blocked: %d" % len(blocked))
    for unit in blocked:
        lines.append("  %s  [damage %d · blocked %s · %s]"
                     % (unit["key"], unit["damage"]["total"], _span(unit["state_for"]),
                        ", ".join(unit["tasks"]) or "no task"))
        for reason in unit["reasons"][2:]:
            lines.append("       %s" % reason)
    lines.append("merges: %d" % len(report["merges"]))
    for merge in report["merges"]:
        lines.append("  %s + %s at seq %d (%s) → %d tasks"
                     % (merge["key"], merge["task"], merge["seq"], merge["at"], merge["tasks"]))
    lines.append("rejected events: %d" % len(report["rejected"]))
    for rejection in report["rejected"]:
        lines.append("  seq %s id %s %s: %s — %s"
                     % (rejection["seq"], rejection["id"], rejection["kind"],
                        rejection["reason"], rejection["detail"]))
    return "\n".join(lines)


def _read_input(path):
    if path in (None, "-"):
        return sys.stdin.read()
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="schedule.py",
        description="REC-05: read-only scheduling by actual damage and readiness. "
        "Writes nothing; starting a unit is the host's job.",
    )
    sub = parser.add_subparsers(dest="command")
    replay = sub.add_parser("replay", help="replay an ordered event stream into a plan")
    replay.add_argument("file", nargs="?", default="-", help="events file (default: stdin)")
    replay.add_argument("--now", help="fixed clock (RFC3339) for the waiting ages; default: the last event")
    replay.add_argument("--max-concurrent", type=int, help="units that may run at once (default: %d)"
                        % POLICY["max_concurrent"])
    replay.add_argument("--promote-after", type=int, help="seconds before a waiting unit is promoted "
                        "(default: %d)" % POLICY["promote_after"])
    replay.add_argument("--stale-after", type=int, help="seconds before a running unit is flagged "
                        "(default: %d)" % POLICY["stale_after"])
    replay.add_argument("--text", action="store_true", help="print a page for a person, not JSON")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    if args.command != "replay":
        parser.print_help()
        return 0
    overrides = {name: getattr(args, name) for name in ("max_concurrent", "promote_after", "stale_after")
                 if getattr(args, name) is not None}
    try:
        report = decide(load_events(_read_input(args.file)), now=args.now, policy=overrides)
    except (ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2
    print(render(report) if args.text else dump(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())
