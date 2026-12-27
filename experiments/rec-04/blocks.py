"""REC-04 (#422): connect a cross-task block to the ask that carries it and to the recheck its
deadline owes.

Read-only, offline, replayable, fixed clock. An ordered event stream goes in, scheduling decisions
come out:

  * the host declares a task blocked: who blocks it (`blocker`), the material it lacks (`needs`),
    the deadline (`due`) and the escalation path (`escalation`);
  * every material a block still lacks is asked for once from the blocking party, however many
    tasks wait for it (`ask:<blocker>:<material>`);
  * while the deadline has not passed nothing else goes out: a nudge is withheld and recorded;
  * once the deadline has passed, one recheck goes out along the escalation path
    (`recheck:<task>`), and a second nudge does not send a second one;
  * when every material of a block has arrived the task is queued again (`requeue:<task>`), the
    ask and the recheck are satisfied, and a task that is blocked again loses its pending requeue;
  * an event that arrives out of order, repeats a sequence number or an id, or names a block the
    stream never carried is rejected and reported — it changes nothing.

The core is `decide(events, now=None)`: a pure fold over the stream. It reads no clock, opens no
file for writing, starts no process and never calls `harness`: asking, rechecking and queueing are
the host's job. The same events always give the same report, byte for byte.

  python3 -B blocks.py replay [FILE] [--now RFC3339] [--text]

Standard library only, Python 3.9 or later.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from datetime import datetime, timezone

REPORT_SCHEMA = "harness.rec04.report/v1"
IMPLEMENTATION = "rec04-blocks/v1"
KINDS = ("block", "material", "nudge")
ORIGINS = ("real", "annotated", "synthetic")
# What a key may be built from: no colon, no `@`, no `#`, no blank — so a key can be read back.
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/-]*\Z")
MOMENT = re.compile(
    r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,6}))?(Z|[+-]\d{2}:\d{2})\Z"
)

STATE_BLOCKED = "blocked"
STATE_QUEUED = "queued"
DEFECT_NO_PATH = "no-escalation-path"

# What the fold takes on trust; the report carries it, so a reader of one report sees it.
ASSUMPTIONS = (
    "A material is the pair (blocker, material): the same name delivered by another party "
    "unblocks nothing.",
    "A block is the host's word that the task cannot proceed; the fold matches names and never "
    "looks inside the material.",
    "Material that arrived stays arrived: no event takes a delivered material back.",
)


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
            "%s is not an RFC3339 timestamp with a timezone (2026-05-04T09:00:00Z): %r"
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
    text = moment.strftime("%Y-%m-%dT%H:%M:%S")
    if moment.microsecond:
        text += ("." + "%06d" % moment.microsecond).rstrip("0")
    return text + "Z"


def ask_base(blocker, material):
    return "ask:%s:%s" % (blocker, material)


def recheck_base(task):
    return "recheck:%s" % task


def requeue_base(task):
    return "requeue:%s" % task


def key_for(base, attempt):
    """The key the host deduplicates on: the base the first time, `#n` on every later one."""
    return base if attempt == 1 else "%s#%d" % (base, attempt)


# --- the fold ----------------------------------------------------------------------------------


class Engine:
    """The state one ordered stream folds into, and the decisions it makes on the way."""

    def __init__(self):
        self.blocks = {}        # task -> the block that stands for it now
        self.track = {}         # task -> {"recheck": base|None, "requeue": base|None}
        self.arrived = {}       # (blocker, material) -> the event that delivered it
        self.materials = []     # every material fact accepted, in order
        self.events = {}        # id -> what was accepted under it
        self.seqs = {}          # accepted seq -> id
        self.seen_seqs = set()  # every seq that arrived as an integer, applied or not
        self.last_seq = None
        self.last_at = None
        self.open = {}          # base key -> the action that is open or pending under it
        self.attempts = {}      # base key -> how often it was emitted
        self.actions = []       # every action, in the order it was emitted
        self.revoked = []
        self.rejected = []
        self.suppressed = []    # nudges that were withheld, and why
        self.defects = []       # what is wrong with a block the stream did carry
        self.audit = []
        self.origins = {}

    # -- one event --------------------------------------------------------------------------------

    def feed(self, event):
        known = {"seq": None, "id": None, "kind": None, "at": None, "origin": None}
        effects = []
        try:
            seq, at, ident, kind, origin = self._fields(event, known)
            self._order(seq, at, ident)
            getattr(self, "_apply_" + kind)(event, seq, at, ident, effects)
            self.last_seq, self.last_at = seq, at
            self.events[ident] = {"kind": kind, "seq": seq, "at": at}
            self.seqs[seq] = ident
            self.origins[origin] = self.origins.get(origin, 0) + 1
            self._recompute(seq, at, ident, effects, "event")
            outcome, reason, detail = "accepted", None, None
        except Rejected as rejection:
            outcome, reason, detail = "rejected", rejection.reason, rejection.detail
            self.rejected.append({
                "seq": known["seq"],
                "id": known["id"],
                "kind": known["kind"],
                "at": format_moment(known["at"]) if known["at"] else None,
                "reason": reason,
                "detail": detail,
            })
        entry = {
            "seq": known["seq"],
            "id": known["id"],
            "kind": known["kind"],
            "at": format_moment(known["at"]) if known["at"] else None,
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
        if not isinstance(kind, str) or kind not in KINDS:
            raise Rejected("malformed", "kind must be one of %s: %r" % (", ".join(KINDS), kind))
        known["kind"] = kind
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

    def _names(self, event, field):
        """A list of names without a repeat. An empty list is malformed: nothing can be asked for."""
        value = event.get(field)
        if not isinstance(value, list) or not value:
            raise Rejected("malformed", "%s must be a non-empty list of names: %r" % (field, value))
        names = []
        for item in value:
            if not isinstance(item, str) or not NAME.match(item):
                raise Rejected(
                    "malformed",
                    "%s holds something that is not a name of letters, digits, dot, slash, dash "
                    "or underscore: %r" % (field, item),
                )
            if item in names:
                raise Rejected("malformed", "%s lists %s twice" % (field, item))
            names.append(item)
        return names

    def _escalation(self, event):
        """The escalation path, possibly empty: a block with nowhere to escalate is a defect, not
        a malformed event — it still holds the task (see README, 升级路径缺失)."""
        if "escalation" not in event:
            return []
        value = event["escalation"]
        if not isinstance(value, list):
            raise Rejected("malformed", "escalation must be a list of names: %r" % (value,))
        path = []
        for item in value:
            if not isinstance(item, str) or not NAME.match(item):
                raise Rejected(
                    "malformed",
                    "escalation holds something that is not a name of letters, digits, dot, "
                    "slash, dash or underscore: %r" % (item,),
                )
            if item in path:
                raise Rejected("malformed", "escalation lists %s twice" % item)
            path.append(item)
        return path

    def _apply_block(self, event, seq, at, ident, effects):
        task = self._name(event, "task")
        blocker = self._name(event, "blocker")
        needs = self._names(event, "needs")
        due = parse_moment(event.get("due"), "due")
        escalation = self._escalation(event)
        signature = (blocker, tuple(needs), due, tuple(escalation))
        standing = self.blocks.get(task)
        if standing is not None and standing["signature"] == signature:
            # The same fact restated under another id: nothing is asked, nothing is rechecked.
            effects.append({"effect": "bound-again", "task": task})
            return
        if standing is not None and standing["state"] == STATE_BLOCKED:
            raise Rejected(
                "conflict",
                "%s is already blocked by %s on %s until %s; a block that changes must wait for "
                "the material, or the task needs another id"
                % (
                    task,
                    standing["blocker"],
                    ", ".join(standing["needs"]),
                    format_moment(standing["due"]),
                ),
            )
        record = {
            "task": task,
            "blocker": blocker,
            "needs": needs,
            "due": due,
            "escalation": escalation,
            "signature": signature,
            "state": STATE_BLOCKED,
            "missing": list(needs),
            "event": ident,
            "seq": seq,
            "at": at,
        }
        self.blocks[task] = record
        track = self.track.setdefault(task, {"recheck": None, "requeue": None})
        track["recheck"] = None  # a new block is a new deadline, and a new recheck is owed for it
        if not escalation:
            self.defects.append({
                "task": task,
                "what": DEFECT_NO_PATH,
                "blocker": blocker,
                "needs": list(needs),
                "due": format_moment(due),
                "by": ident,
                "seq": seq,
                "at": format_moment(at),
                "detail": "%s is held until the material arrives, but the block names nobody to "
                          "escalate to when it comes due" % task,
            })
        effects.append({
            "effect": "blocked",
            "task": task,
            "blocker": blocker,
            "needs": list(needs),
            "due": format_moment(due),
            "escalation": list(escalation),
        })

    def _apply_material(self, event, seq, at, ident, effects):
        blocker = self._name(event, "blocker")
        material = self._name(event, "material")
        pair = (blocker, material)
        if pair in self.arrived:
            effects.append({
                "effect": "already-arrived",
                "blocker": blocker,
                "material": material,
                "of": self.arrived[pair]["event"],
            })
            return
        needed_by = sorted(
            task
            for task, record in self.blocks.items()
            if record["blocker"] == blocker and material in record["needs"]
        )
        self.arrived[pair] = {"event": ident, "seq": seq, "at": at}
        self.materials.append({
            "blocker": blocker,
            "material": material,
            "event": ident,
            "seq": seq,
            "at": format_moment(at),
            "needed_by": needed_by,
        })
        effects.append({
            "effect": "arrived",
            "blocker": blocker,
            "material": material,
            "needed_by": needed_by,
        })

    def _apply_nudge(self, event, seq, at, ident, effects):
        task = self._name(event, "task")
        record = self.blocks.get(task)
        if record is None:
            raise Rejected(
                "missing-reference", "no block event for %s is in the stream" % task
            )
        if record["state"] != STATE_BLOCKED:
            raise Rejected(
                "conflict",
                "%s is not blocked: every material %s owed it has arrived"
                % (task, record["blocker"]),
            )
        entry = {
            "task": task,
            "blocker": record["blocker"],
            "needs": list(record["missing"]),
            "due": format_moment(record["due"]),
            "by": ident,
            "seq": seq,
            "at": format_moment(at),
        }
        if at < record["due"]:
            entry["reason"] = "not-due"
            entry["in"] = int((record["due"] - at).total_seconds())
            self.suppressed.append(entry)
            effects.append({
                "effect": "suppressed",
                "reason": "not-due",
                "task": task,
                "due": format_moment(record["due"]),
                "in": entry["in"],
            })
            return
        base = self.track[task]["recheck"]
        if base is not None:
            entry["reason"] = "already-rechecked"
            entry["key"] = self.open[base]["key"] if base in self.open else None
            self.suppressed.append(entry)
            effects.append({
                "effect": "suppressed",
                "reason": "already-rechecked",
                "task": task,
                "key": entry["key"],
            })
            return
        # Due, and no recheck yet: the recheck is emitted below, by the rule that owes it.
        effects.append({"effect": "due", "task": task})

    # -- deciding ---------------------------------------------------------------------------------

    def _recompute(self, seq, at, ident, effects, trigger):
        """Take back what the state undid, then emit what is owed that was not emitted."""
        asks = {}
        due = []
        queued = []
        for task in sorted(self.blocks):
            record = self.blocks[task]
            missing = [m for m in record["needs"] if (record["blocker"], m) not in self.arrived]
            record["missing"] = missing
            record["state"] = STATE_BLOCKED if missing else STATE_QUEUED
            track = self.track[task]
            if missing:
                for material in missing:
                    base = ask_base(record["blocker"], material)
                    need = asks.setdefault(
                        base, {"blocker": record["blocker"], "material": material, "tasks": []}
                    )
                    need["tasks"].append(task)
                if track["recheck"] is None and at is not None and at >= record["due"]:
                    due.append(task)
            elif track["requeue"] is None:
                queued.append(task)
        for base in sorted(self.open):
            action = self.open[base]
            kind = action["kind"]
            if kind == "ask":
                if (action["blocker"], action["material"]) in self.arrived:
                    self._close(action, "satisfied", seq, at, ident)
                    effects.append({"effect": "satisfied", "key": action["key"]})
                elif base in asks:
                    action["tasks"] = asks[base]["tasks"]
            elif kind == "recheck":
                if self.blocks[action["task"]]["state"] != STATE_BLOCKED:
                    self._close(action, "satisfied", seq, at, ident)
                    effects.append({"effect": "satisfied", "key": action["key"]})
            elif kind == "requeue":
                if self.blocks[action["task"]]["state"] == STATE_BLOCKED:
                    self._close(action, "revoked", seq, at, ident)
                    action["reason"] = "reblocked"
                    self.revoked.append({
                        "key": action["key"],
                        "task": action["task"],
                        "reason": "reblocked",
                        "by": ident,
                        "seq": seq,
                        "at": format_moment(at),
                    })
                    self.track[action["task"]]["requeue"] = None
                    effects.append({
                        "effect": "revoked", "key": action["key"], "reason": "reblocked"
                    })
        for base in sorted(asks):
            if base in self.open:
                continue
            need = asks[base]
            self._emit(base, {
                "kind": "ask",
                "blocker": need["blocker"],
                "material": need["material"],
                "tasks": need["tasks"],
                "why": "%s owes %s to %s"
                       % (need["blocker"], need["material"], ", ".join(need["tasks"])),
            }, seq, at, ident, effects, trigger)
        for task in due:
            record = self.blocks[task]
            base = recheck_base(task)
            path = list(record["escalation"])
            action = {
                "kind": "recheck",
                "task": task,
                "blocker": record["blocker"],
                "needs": list(record["missing"]),
                "due": format_moment(record["due"]),
                "escalation": path,
                "to": path[0] if path else None,
                "why": "%s is past its deadline %s and still lacks %s"
                       % (task, format_moment(record["due"]), ", ".join(record["missing"])),
            }
            if not path:
                action["defect"] = DEFECT_NO_PATH
            self._emit(base, action, seq, at, ident, effects, trigger)
            self.track[task]["recheck"] = base
        for task in queued:
            record = self.blocks[task]
            base = requeue_base(task)
            self._emit(base, {
                "kind": "requeue",
                "task": task,
                "blocker": record["blocker"],
                "materials": list(record["needs"]),
                "why": "every material %s owed %s has arrived" % (record["blocker"], task),
            }, seq, at, ident, effects, trigger)
            self.track[task]["requeue"] = base

    def _emit(self, base, action, seq, at, ident, effects, trigger):
        attempt = self.attempts.get(base, 0) + 1
        self.attempts[base] = attempt
        action["base"] = base
        action["attempt"] = attempt
        action["key"] = key_for(base, attempt)
        action["status"] = "pending" if action["kind"] == "requeue" else "open"
        action["trigger"] = trigger  # "event", or "clock" when the fixed clock of the report owed it
        action["emitted_seq"] = seq
        action["emitted_at"] = format_moment(at)
        action["emitted_by"] = ident
        action["_emitted"] = at  # the moment itself, for open_for; never shown
        self.open[base] = action
        self.actions.append(action)
        effects.append({"effect": "emitted", "key": action["key"], "kind": action["kind"]})

    def _close(self, action, status, seq, at, ident):
        action["status"] = status
        action["closed_seq"] = seq
        action["closed_at"] = format_moment(at)
        action["closed_by"] = ident
        del self.open[action["base"]]

    # -- the report -------------------------------------------------------------------------------

    def report(self, now=None):
        as_of = parse_moment(now, "now") if now is not None else self.last_at
        if as_of is not None:
            # The fixed clock: whatever the stream's own last event did not reach, `--now` does.
            self._recompute(None, as_of, None, [], "clock")
        actions = [self._action_view(action, as_of) for action in self.actions]
        accepted = sum(1 for entry in self.audit if entry["outcome"] == "accepted")
        ordered = sorted(self.seen_seqs)
        return {
            "schema": REPORT_SCHEMA,
            "implementation": IMPLEMENTATION,
            "as_of": format_moment(as_of) if as_of else None,
            "counts": {
                "events": len(self.audit),
                "accepted": accepted,
                "rejected": len(self.rejected),
            },
            "origins": dict(sorted(self.origins.items())),
            "gaps": [
                {"after": before, "before": after}
                for before, after in zip(ordered, ordered[1:])
                if after - before > 1
            ],
            "actions": actions,
            "open": [action["key"] for action in actions if action["status"] in ("open", "pending")],
            "rejected": list(self.rejected),
            "suppressed": list(self.suppressed),
            "revoked": list(self.revoked),
            "defects": list(self.defects),
            "materials": [dict(material) for material in self.materials],
            "tasks": [self._task_view(task, as_of) for task in sorted(self.blocks)],
            "assumptions": list(ASSUMPTIONS),
            "audit": list(self.audit),
        }

    def _action_view(self, action, as_of):
        view = {}
        for field, value in action.items():
            if isinstance(value, datetime):
                continue  # `_emitted`, kept only to measure open_for
            if isinstance(value, list):
                value = list(value)
            elif isinstance(value, dict):
                value = dict(value)
            view[field] = value
        if action["status"] in ("open", "pending") and as_of is not None:
            # A fixed clock only: `as_of` is `--now` or the last accepted event, never the wall.
            view["open_for"] = max(0, int((as_of - action["_emitted"]).total_seconds()))
        return view

    def _task_view(self, task, as_of):
        record = self.blocks[task]
        track = self.track[task]
        asks = [
            self.open[ask_base(record["blocker"], material)]["key"]
            for material in record["missing"]
            if ask_base(record["blocker"], material) in self.open
        ]
        recheck = track["recheck"]
        requeue = track["requeue"]
        return {
            "task": task,
            "state": record["state"],
            "blocker": record["blocker"],
            "needs": list(record["needs"]),
            "due": format_moment(record["due"]),
            "due_in": int((record["due"] - as_of).total_seconds()) if as_of is not None else None,
            "overdue": bool(
                as_of is not None and record["state"] == STATE_BLOCKED and as_of >= record["due"]
            ),
            "escalation": list(record["escalation"]),
            "arrived": [m for m in record["needs"] if (record["blocker"], m) in self.arrived],
            "waiting_for": list(record["missing"]),
            "ask": asks,
            "recheck": self.open[recheck]["key"] if recheck in self.open else None,
            "requeue": self.open[requeue]["key"] if requeue in self.open else None,
            "defect": DEFECT_NO_PATH if not record["escalation"] else None,
        }


def decide(events, now=None):
    """Fold an ordered stream into a report. Reads no clock; `now` is the fixed one, if given."""
    engine = Engine()
    for event in events:
        engine.feed(event)
    return engine.report(now)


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


def _span(seconds):
    seconds = abs(seconds)
    if seconds < 60:
        return "%ds" % seconds
    if seconds < 3600:
        return "%dm%02ds" % (seconds // 60, seconds % 60)
    if seconds < 86400:
        return "%dh%02dm" % (seconds // 3600, (seconds % 3600) // 60)
    return "%dd%02dh" % (seconds // 86400, (seconds % 3600) // 3600)


def render(report):
    """The report as a page a person can read."""
    lines = [
        "REC-04 %s · as of %s" % (report["schema"], report["as_of"] or "no accepted event"),
        "events %d · accepted %d · rejected %d%s"
        % (
            report["counts"]["events"],
            report["counts"]["accepted"],
            report["counts"]["rejected"],
            "".join(" · %s=%d" % pair for pair in report["origins"].items()),
        ),
    ]
    open_actions = [a for a in report["actions"] if a["status"] in ("open", "pending")]
    lines.append("open actions: %d" % len(open_actions))
    for action in open_actions:
        if action["kind"] == "ask":
            lines.append(
                "  %s  [ask] %s owes %s to %s · open for %s"
                % (
                    action["key"],
                    action["blocker"],
                    action["material"],
                    ", ".join(action["tasks"]),
                    _span(action.get("open_for", 0)),
                )
            )
        elif action["kind"] == "recheck":
            lines.append(
                "  %s  [recheck] %s past %s → %s · open for %s%s"
                % (
                    action["key"],
                    action["task"],
                    action["due"],
                    action["to"] or "nobody (no escalation path)",
                    _span(action.get("open_for", 0)),
                    " (by the clock)" if action["trigger"] == "clock" else "",
                )
            )
        else:
            lines.append(
                "  %s  [requeue] %s · pending for %s"
                % (action["key"], action["task"], _span(action.get("open_for", 0)))
            )
    for action in report["actions"]:
        if action["status"] in ("open", "pending"):
            continue
        lines.append(
            "  %s  [%s] %s at %s%s"
            % (
                action["key"],
                action["kind"],
                action["status"],
                action["closed_at"],
                (" (%s)" % action["reason"]) if action.get("reason") else "",
            )
        )
    lines.append("suppressed nudges: %d" % len(report["suppressed"]))
    for entry in report["suppressed"]:
        lines.append(
            "  %s at %s: %s%s"
            % (
                entry["task"],
                entry["at"],
                entry["reason"],
                (" (due in %s)" % _span(entry["in"])) if entry.get("in") is not None else "",
            )
        )
    lines.append("rejected events: %d" % len(report["rejected"]))
    for rejection in report["rejected"]:
        lines.append(
            "  seq %s id %s %s: %s — %s"
            % (
                rejection["seq"],
                rejection["id"],
                rejection["kind"],
                rejection["reason"],
                rejection["detail"],
            )
        )
    if report["gaps"]:
        lines.append(
            "sequence gaps (informational): "
            + ", ".join("%d→%d" % (gap["after"], gap["before"]) for gap in report["gaps"])
        )
    lines.append("tasks: %d" % len(report["tasks"]))
    for task in report["tasks"]:
        lines.append(
            "  %s  %s · blocked by %s · needs %s · due %s%s"
            % (
                task["task"],
                task["state"],
                task["blocker"],
                ", ".join(task["needs"]),
                task["due"],
                (" · overdue by %s" % _span(task["due_in"]))
                if task["overdue"]
                else (" · due in %s" % _span(task["due_in"]) if task["due_in"] is not None else ""),
            )
        )
        if task["waiting_for"]:
            lines.append("    waiting for %s → %s" % (
                ", ".join(task["waiting_for"]), ", ".join(task["ask"]) or "no ask"))
        for defect in report["defects"]:
            if defect["task"] == task["task"]:
                lines.append("    defect: %s — %s" % (defect["what"], defect["detail"]))
    return "\n".join(lines)


def _read_input(path):
    if path in (None, "-"):
        return sys.stdin.read()
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="blocks.py",
        description="REC-04: read-only decisions that connect a cross-task block to its ask and to "
        "the recheck its deadline owes. Writes nothing; asking, rechecking and queueing are the "
        "host's job.",
    )
    sub = parser.add_subparsers(dest="command")
    replay = sub.add_parser("replay", help="replay an ordered event stream into a report")
    replay.add_argument("file", nargs="?", default="-", help="events file (default: stdin)")
    replay.add_argument("--now", help="fixed clock (RFC3339) the report is dated by; default: the last event")
    replay.add_argument("--text", action="store_true", help="print a page for a person, not JSON")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    if args.command != "replay":
        parser.print_help()
        return 0
    try:
        report = decide(load_events(_read_input(args.file)), now=args.now)
    except (ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2
    print(render(report) if args.text else dump(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())
