#!/usr/bin/env python3
"""REC-08 (#503): agent liveness classification, confirmed-exit takeover and alerts.

A pure decision module. It reads no clock (the caller passes `now`), no environment, no
network and no file; the same signals with the same `now` give the same bytes on any machine.

    classify(signal, now, policy) -> one of completed | explicit_error | process_dead |
                                     no_progress | running, with the reason
    Watch(policy, work_item).observe(signal, now) -> alert, escalation or takeover decision
    Watch.tick(now) -> runs a takeover whose backoff has elapsed
    redact(text) -> one line of free text with credentials removed, never prompt text

What it is not: an executor. The host reports the signals (pid liveness, the lane record's
standing, Claude Code's result.is_error, exit status, last progress) and enforces the writer
rule: only the active generation may write. README.md, "集成边界", says what the host owns.

Standard library only, Python 3.9 compatible.
Run the tests: python3 experiments/rec-08/tests/test_rec08.py
"""
from __future__ import annotations

import json
import re
from datetime import datetime, timedelta, timezone

SIGNAL_SCHEMA = "harness.liveness.signal/v1"
EVENT_SCHEMA = "harness.liveness.event/v1"
VERDICT_SCHEMA = "harness.liveness.verdict/v1"
WATCH_SCHEMA = "harness.liveness.watch/v1"

STATES = ("completed", "explicit_error", "process_dead", "no_progress", "running")
FAILURE_STATES = ("explicit_error", "process_dead", "no_progress")

DEFAULT_POLICY = {
    "stall_after": "30m",
    "backoff_base": "30s",
    "backoff_factor": 2,
    "backoff_max": "10m",
    "max_generations": 3,
}

IGNORED_SIGNAL_FIELDS = (
    "prompt", "messages", "transcript", "argv", "command", "env", "environment",
    "stdout", "stderr", "output",
)

# What a carried record may contain. It is an allow-list: nothing else leaves a round.
CARRIED_FIELDS = (
    "generation", "run", "state", "reason", "started_at", "last_progress_at", "lane_standing",
    "lane_updated_at", "tool_calls", "exit_code", "result_is_error", "checks_passed", "delivered",
    "ended_at", "note",
)

# --- time ------------------------------------------------------------------------------------


def parse_time(text) -> datetime:
    """An RFC 3339 moment with a zone, as UTC. Anything else is a ValueError."""
    if not isinstance(text, str) or not text.strip():
        raise ValueError("a time is a string like 2026-12-27T16:00:00Z")
    text = text.strip()
    if text.endswith(("Z", "z")):
        text = text[:-1] + "+00:00"
    moment = datetime.fromisoformat(text)
    if moment.tzinfo is None:
        raise ValueError("a time without a zone cannot be ordered: %r" % (text,))
    return moment.astimezone(timezone.utc)


def fmt_time(moment) -> str:
    moment = moment.astimezone(timezone.utc)
    if moment.microsecond:
        return moment.strftime("%Y-%m-%dT%H:%M:%S.%fZ")
    return moment.strftime("%Y-%m-%dT%H:%M:%SZ")


# A small duration parser with `s m h d`, matching the other REC experiments.
_DURATION = re.compile(r"(\d+)([smhd])")
_UNITS = {"s": 1, "m": 60, "h": 3600, "d": 86400}


def parse_duration(text) -> timedelta:
    """`30m`, `2h`, `1h30m`, `7d`: digits with a unit, nothing else."""
    if not isinstance(text, str) or not re.fullmatch(r"(?:\d+[smhd])+", text):
        raise ValueError("a duration is digits with s, m, h or d, like 30m: %r" % (text,))
    return timedelta(seconds=sum(int(n) * _UNITS[unit] for n, unit in _DURATION.findall(text)))


class Policy:
    """Stall threshold, takeover backoff and the generation budget. Part of the protocol."""

    def __init__(self, **values):
        merged = dict(DEFAULT_POLICY)
        for name, value in values.items():
            if name not in DEFAULT_POLICY:
                raise ValueError("unknown policy key %r" % (name,))
            merged[name] = value
        self.text = merged
        self.stall_after = parse_duration(merged["stall_after"])
        self.backoff_base = parse_duration(merged["backoff_base"])
        self.backoff_factor = merged["backoff_factor"]
        if not isinstance(self.backoff_factor, int) or isinstance(self.backoff_factor, bool) \
                or self.backoff_factor < 1:
            raise ValueError("backoff_factor is an integer >= 1")
        self.backoff_max = parse_duration(merged["backoff_max"])
        self.max_generations = merged["max_generations"]
        if not isinstance(self.max_generations, int) or isinstance(self.max_generations, bool) \
                or self.max_generations < 1:
            raise ValueError("max_generations is an integer >= 1")

    def as_dict(self) -> dict:
        return dict(self.text)

    def backoff(self, generation: int) -> timedelta:
        """How long takeover from `generation` to its successor waits."""
        seconds = self.backoff_base.total_seconds() * (self.backoff_factor ** (generation - 1))
        return timedelta(seconds=min(seconds, self.backoff_max.total_seconds()))


def policy_from_protocol(protocol: dict) -> Policy:
    return Policy(**protocol["policy"])


# --- redaction -------------------------------------------------------------------------------

# (pattern, replacement). ORDER matters: a private key block before its header lines, URL
# userinfo before key=value, Authorization before a bare token= rule.
_REDACTIONS = [
    (re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----", re.S),
     "[redacted]"),
    (re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*", re.S), "[redacted]"),
    (re.compile(r"\b(?:sk|rk|pk)-(?:proj-|ant-)?[A-Za-z0-9_-]{8,}"), "[redacted]"),
    (re.compile(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{8,}"), "[redacted]"),
    (re.compile(r"\bgithub_pat_[A-Za-z0-9_]{8,}"), "[redacted]"),
    (re.compile(r"\bAKIA[0-9A-Z]{12,}\b"), "[redacted]"),
    (re.compile(r"\bxox[baprs]-[A-Za-z0-9-]{8,}"), "[redacted]"),
    (re.compile(r"\b[a-z][a-z0-9+.-]*://[^/\s:@]+:[^/\s@]+@"), "[redacted]@"),
    (re.compile(r"(?i)\b(?:bearer|basic)\s+[A-Za-z0-9._~+/=-]{6,}"), "[redacted]"),
    (re.compile(r"(?i)\b(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|"
                r"authorization)\s*[:=]\s*[\"']?[^\s\"',;]+"), "[redacted]"),
]

REDACT_LIMIT = 200


def redact(text) -> str:
    """Free text as one safe line: every credential shape replaced with [redacted], cut at 200.

    Prompt text never reaches here: the record builders copy an allow-list of fields, so a
    `prompt` or `transcript` in the signal is not read at all.
    """
    if text is None:
        return ""
    line = " ".join(str(text).split())
    if not line:
        return ""
    for pattern, replacement in _REDACTIONS:
        line = pattern.sub(replacement, line)
    if len(line) > REDACT_LIMIT:
        line = line[:REDACT_LIMIT]
    return line


def redaction_hits(text) -> list:
    """Which credential shapes a raw string still contains (for tests and audit)."""
    hits = []
    for pattern, _ in _REDACTIONS:
        if pattern.search(str(text or "")):
            hits.append(pattern.pattern)
    return hits


# --- signals and classification ---------------------------------------------------------------

_PID = re.compile(r"[0-9]+")
_IDENTITY = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:-]{0,127}")
_WORK_ITEM = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:#-]{0,127}")


def work_item_problem(value) -> str:
    """Why a work item id is not one, or empty when it is fine."""
    if not isinstance(value, str) or not value.strip():
        return "missing"
    value = value.strip()
    if _PID.fullmatch(value):
        return "pid_like"
    if "/" in value or "\\" in value or value.startswith(("~", ".")):
        return "path_like"
    if "@" in value:
        return "account_like"
    if not _WORK_ITEM.fullmatch(value):
        return "malformed"
    return ""


def identity_problem(value) -> str:
    """Why a run id is not one, or empty when it is fine (pid, path and account shapes refused)."""
    if not isinstance(value, str) or not value.strip():
        return "missing"
    value = value.strip()
    if _PID.fullmatch(value):
        return "pid_like"
    if "/" in value or "\\" in value or value.startswith(("~", ".")):
        return "path_like"
    if "@" in value:
        return "account_like"
    if not _IDENTITY.fullmatch(value):
        return "malformed"
    return ""


def is_generation(value) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value >= 1


def signal_problem(signal) -> str:
    """Why this observation cannot be classified, or empty when it can."""
    if not isinstance(signal, dict):
        return "not_an_object"
    problem = work_item_problem(signal.get("work_item"))
    if problem:
        return "work_item_" + problem
    run = signal.get("run")
    if run:
        problem = identity_problem(run)
        if problem:
            return "run_" + problem
    if not is_generation(signal.get("generation")):
        return "generation_not_positive_integer"
    for key in ("pid_alive", "exit_confirmed", "result_is_error", "error_reported",
                "delivered", "checks_passed", "explicit_stop"):
        value = signal.get(key)
        if value is not None and not isinstance(value, bool):
            return key + "_not_boolean"
    exit_code = signal.get("exit_code")
    if exit_code is not None and (not isinstance(exit_code, int) or isinstance(exit_code, bool)):
        return "exit_code_not_integer"
    calls = signal.get("tool_calls")
    if calls is not None and (not isinstance(calls, int) or isinstance(calls, bool) or calls < 0):
        return "tool_calls_not_non_negative_integer"
    for key in ("started_at", "last_progress_at", "lane_updated_at"):
        value = signal.get(key)
        if value is not None:
            try:
                parse_time(value)
            except ValueError:
                return key + "_not_rfc3339_with_zone"
    return ""


def delivery_proof(signal: dict) -> bool:
    """Delivery is proven by a passed check, a recorded delivery or a done lane standing.

    A failed check voids every claim: a worker's word and a count of tool calls prove nothing.
    """
    if signal.get("checks_passed") is False:
        return False
    if signal.get("delivered") is True or signal.get("checks_passed") is True:
        return True
    return signal.get("lane_standing") == "done"


def error_signal(signal: dict):
    """The error signal that is present, in precedence order, or None."""
    if signal.get("result_is_error") is True:
        return "result_is_error"
    exit_code = signal.get("exit_code")
    if isinstance(exit_code, int) and not isinstance(exit_code, bool) and exit_code != 0:
        return "non_zero_exit"
    if signal.get("error_reported") is True:
        return "error_reported"
    return None


def ended_confirmed(signal: dict) -> bool:
    """The old process is confirmed gone. A live pid always overrides a confirmation."""
    if signal.get("pid_alive") is True:
        return False
    exit_code = signal.get("exit_code")
    return (
        signal.get("pid_alive") is False
        or signal.get("exit_confirmed") is True
        or signal.get("lane_standing") == "interrupted"
        or (isinstance(exit_code, int) and not isinstance(exit_code, bool))
    )


def silence_reference(signal: dict):
    """(reference field, RFC3339 moment) for measuring silence, or (None, None)."""
    for key in ("last_progress_at", "lane_updated_at", "started_at"):
        value = signal.get(key)
        if value is not None:
            return key, parse_time(value)
    return None, None


def classify(signal: dict, now, policy: Policy = None) -> dict:
    """Classify one execution instance at `now`. Pure: reads nothing but its arguments."""
    policy = policy or Policy()
    moment = parse_time(now) if isinstance(now, str) else now
    if moment.tzinfo is None:
        raise ValueError("now needs a zone")
    moment = moment.astimezone(timezone.utc)
    problem = signal_problem(signal)
    if problem:
        raise ValueError(problem)

    proof = delivery_proof(signal)
    error = error_signal(signal)
    ended = ended_confirmed(signal)
    pid_alive = signal.get("pid_alive")
    ref_key, ref_at = silence_reference(signal)
    silence_seconds = None
    if ref_at is not None:
        silence_seconds = round((moment - ref_at).total_seconds(), 3)
    tool_calls = signal.get("tool_calls")
    tool_calls = 0 if tool_calls is None else tool_calls

    state, reason = "running", "no_reference_time"
    if proof and error is None:
        state, reason = "completed", "delivery_proven"
    elif error is not None:
        state, reason = "explicit_error", error
    elif ended:
        exit_code = signal.get("exit_code")
        if exit_code == 0:
            state, reason = "process_dead", "ended_without_delivery"
        else:
            state, reason = "process_dead", "process_gone"
    elif ref_at is not None and silence_seconds >= policy.stall_after.total_seconds():
        state, reason = "no_progress", "silent_past_stall"
    elif ref_at is not None:
        state, reason = "running", "progress_within_stall"
    # No reference time and not ended: nothing to measure silence against; a live process with
    # no progress timestamp stays `running` rather than being killed on a guess.

    return {
        "schema": VERDICT_SCHEMA,
        "state": state,
        "reason": reason,
        "work_item": signal["work_item"],
        "generation": signal["generation"],
        "run": signal.get("run") or "",
        "at": fmt_time(moment),
        "delivered": proof,
        "checks_passed": signal.get("checks_passed"),
        "tool_calls": tool_calls,
        "error_signal": error,
        "ended_confirmed": ended,
        "pid_alive": pid_alive,
        "explicit_stop": bool(signal.get("explicit_stop")) or signal.get("lane_standing") == "stopped",
        "silence_seconds": silence_seconds,
        "silence_reference": ref_key,
        "note": redact(signal.get("note") or signal.get("error_message") or ""),
    }


# --- the watchdog -----------------------------------------------------------------------------

def failure_key(work_item: str, generation: int) -> str:
    """One failure is one execution instance."""
    return "%s:g%d" % (work_item, generation)


def alert_key(work_item: str, generation: int) -> str:
    return "alert:%s:g%d" % (work_item, generation)


def escalation_key(work_item: str, generation: int, reason: str) -> str:
    return "escalation:%s:g%d:%s" % (work_item, generation, reason)


def takeover_key(work_item: str, new_generation: int) -> str:
    return "takeover:%s:g%d" % (work_item, new_generation)


def completed_key(work_item: str, generation: int) -> str:
    return "completed:%s:g%d" % (work_item, generation)


def carried_record(signal: dict, verdict: dict, ended_at: str = None) -> dict:
    """The previous round's record, built from the allow-list only, free text redacted."""
    record = {
        "generation": signal["generation"],
        "run": signal.get("run") or "",
        "state": verdict["state"],
        "reason": verdict["reason"],
        "started_at": signal.get("started_at"),
        "last_progress_at": signal.get("last_progress_at"),
        "lane_standing": signal.get("lane_standing") or "",
        "lane_updated_at": signal.get("lane_updated_at"),
        "tool_calls": verdict["tool_calls"],
        "exit_code": signal.get("exit_code"),
        "result_is_error": signal.get("result_is_error"),
        "checks_passed": signal.get("checks_passed"),
        "delivered": verdict["delivered"],
        "ended_at": ended_at if verdict["ended_confirmed"] else None,
        "note": redact(signal.get("note") or signal.get("error_message") or ""),
    }
    return {key: record[key] for key in CARRIED_FIELDS}


def alert_message(verdict: dict, note: str = "") -> str:
    """One visible line: what failed and why, never prompt text or a credential."""
    parts = ["executor %s generation %d: %s (%s)" % (
        verdict["work_item"], verdict["generation"], verdict["state"], verdict["reason"])]
    details = []
    if verdict.get("exit_code") is not None:
        details.append("exit_code=%s" % verdict["exit_code"])
    if verdict.get("result_is_error") is not None:
        details.append("result_is_error=%s" % str(verdict["result_is_error"]).lower())
    if verdict.get("tool_calls"):
        details.append("tool_calls=%d" % verdict["tool_calls"])
    if verdict.get("silence_seconds") is not None:
        details.append("silent=%ss" % verdict["silence_seconds"])
    if details:
        parts.append("[" + ", ".join(details) + "]")
    if note:
        parts.append("- " + note)
    return redact(" ".join(parts))


def event(kind: str, key: str, at: str, work_item: str, generation: int, state: str,
          reason: str, title: str, message: str, urgent: bool = False, **extra) -> dict:
    record = {
        "schema": EVENT_SCHEMA,
        "kind": kind,
        "key": key,
        "at": at,
        "work_item": work_item,
        "generation": generation,
        "state": state,
        "reason": reason,
        "urgent": bool(urgent),
        "title": redact(title),
        "message": redact(message),
    }
    record.update(extra)
    return record


class Watch:
    """The stateful episode judge over one work item's signals.

    Pure in the same sense as `classify`: no clock, no environment, no I/O. The host feeds
    signals with `now` and appends the emitted `events` to its persistent log (see EventLog),
    which deduplicates on each event's `key` across restarts.
    """

    def __init__(self, policy: Policy = None, work_item: str = None, seen_keys=()):
        self.policy = policy or Policy()
        self.work_item = work_item
        self.active_generation = 1
        self.active_run = ""
        self.closed = False
        self.pending = None
        self.events = []
        self.suppressed = []
        self.refused = []
        self.seen_keys = set(seen_keys or ())
        self.alerted = set()
        self.escalated = set()
        self.taken_over = set()
        self.completed = set()
        # The active generation whose process is confirmed ended (or closed): it may not write.
        self.ended_generation = None
        self.last_verdict = None
        self._restore_from_keys()

    def _restore_from_keys(self) -> None:
        """Adopt state from keys already in the persistent log.

        A watchdog restarted from its event log must not repeat a takeover, emit an alert for a
        failure already alerted, or spawn a generation the log already recorded. Keys carry the
        work item, the generation and the decision; nothing else is needed to restore them.
        """
        prefix = self.work_item or ""
        for key in self.seen_keys:
            parts = key.split(":")
            if len(parts) < 3 or (prefix and parts[1] != prefix):
                continue
            kind, work_item, token = parts[0], parts[1], parts[2]
            if kind == "takeover" and token.startswith("g") and token[1:].isdigit():
                new = int(token[1:])
                self.taken_over.add(new)
                self.active_generation = max(self.active_generation, new)
            elif kind == "alert" and token.startswith("g") and token[1:].isdigit():
                self.alerted.add(int(token[1:]))
            elif kind == "escalation" and len(parts) >= 4 and token.startswith("g") \
                    and token[1:].isdigit():
                self.escalated.add((int(token[1:]), ":".join(parts[3:])))
            elif kind == "completed" and token.startswith("g") and token[1:].isdigit():
                self.completed.add(int(token[1:]))
        if self.completed:
            self.closed = True

    # -- queries --

    def may_write(self, generation: int, run: str = None) -> bool:
        """Only the active generation of an open work item may write.

        While a takeover is pending nobody may write: the old generation is confirmed ended and
        the new one has not started. After a takeover only the new generation may write.
        """
        if self.closed or self.pending is not None:
            return False
        if generation != self.active_generation or self.ended_generation == generation:
            return False
        if run and self.active_run and run != self.active_run:
            return False
        return True

    def generation_count(self) -> int:
        return self.active_generation

    def budget_left(self) -> int:
        return max(0, self.policy.max_generations - self.active_generation)

    def pending_takeover(self):
        return dict(self.pending) if self.pending else None

    def _once(self, record: dict) -> bool:
        """Record an event once per key. Returns False when the key was already seen."""
        if record["key"] in self.seen_keys:
            return False
        self.seen_keys.add(record["key"])
        self.events.append(record)
        return True

    def _suppress(self, at: str, generation: int, reason: str, detail: str = "") -> None:
        self.suppressed.append({
            "at": at, "generation": generation, "reason": reason, "detail": detail,
        })

    def _refuse(self, at: str, generation: int, reason: str) -> None:
        self.refused.append({"at": at, "generation": generation, "reason": reason})

    # -- state transitions --

    def tick(self, now):
        """Run a pending takeover whose backoff has elapsed at `now`."""
        moment = parse_time(now) if isinstance(now, str) else now
        at = fmt_time(moment)
        if self.pending is None or self.closed:
            return {"at": at, "action": "none", "takeover": None, "events": []}
        if self.pending["from_generation"] != self.active_generation:
            self.pending = None
            return {"at": at, "action": "none", "takeover": None, "events": []}
        if moment < parse_time(self.pending["due_at"]):
            return {"at": at, "action": "wait_backoff", "takeover": None, "events": [],
                    "due_at": self.pending["due_at"]}
        if not self.pending["ended_confirmed"]:
            self.pending = None
            return {"at": at, "action": "none", "takeover": None, "events": []}
        if self.active_generation >= self.policy.max_generations:
            self.pending = None
            return {"at": at, "action": "none", "takeover": None, "events": []}
        old = self.active_generation
        new = old + 1
        key = takeover_key(self.work_item, new)
        record = event(
            "takeover", key, at, self.work_item, new, "takeover", "previous_generation_ended",
            "takeover %s: generation %d ended (%s); generation %d takes over" % (
                self.work_item, old, self.pending["state"], new),
            "generation %d of %s takes over from generation %d after confirmed exit; "
            "the previous round's record travels with it" % (new, self.work_item, old),
            previous_generation=old,
            carried=dict(self.pending["carried"]),
        )
        emitted = []
        already = key in self.seen_keys
        if self._once(record):
            emitted.append(record)
            self.taken_over.add(new)
        self.active_generation = new
        self.active_run = ""
        self.pending = None
        self.ended_generation = None
        if already:
            # A restarted watchdog whose persistent log already holds this takeover adopts the
            # generation and never starts another writer: the spawn already happened once.
            return {
                "at": at, "action": "suppressed", "takeover": None, "events": [],
                "active_generation": new, "may_write": self.may_write(new),
                "suppressed": [{"at": at, "generation": new, "reason": "duplicate_takeover",
                                "detail": "takeover %s was already emitted" % key}],
            }
        return {
            "at": at, "action": "take_over", "takeover": record, "events": emitted,
            "active_generation": new, "may_write": self.may_write(new),
        }

    def observe(self, signal: dict, now):
        """Feed one observation; alert first, then escalate or schedule/take over."""
        moment = parse_time(now) if isinstance(now, str) else now
        at = fmt_time(moment)
        report = {
            "at": at, "action": "none", "events": [], "suppressed": [], "refused": [],
            "classification": None, "alert": None, "escalation": None, "takeover": None,
            "pending_takeover": None, "may_write": [],
        }
        problem = signal_problem(signal)
        if problem:
            self._refuse(at, signal.get("generation") if isinstance(signal, dict) else 0,
                         "malformed_signal:" + problem)
            report["refused"].append({"reason": "malformed_signal:" + problem})
            report["action"] = "refused"
            return report
        if self.work_item is None:
            self.work_item = signal["work_item"]
        if signal["work_item"] != self.work_item:
            self._refuse(at, signal["generation"], "another_work_item")
            report["refused"].append({"reason": "another_work_item"})
            report["action"] = "refused"
            return report

        generation = signal["generation"]
        before = len(self.suppressed)
        # A due pending takeover runs first, at this moment.
        ticked = self.tick(moment)
        report["events"].extend(ticked.get("events", []))
        for entry in ticked.get("suppressed", []):
            self._suppress(entry["at"], entry["generation"], entry["reason"], entry.get("detail", ""))

        if generation < self.active_generation:
            self._suppress(at, generation, "stale_generation",
                           "active generation is %d" % self.active_generation)
            report["action"] = "suppressed"
            report["suppressed"] = self.suppressed[before:]
            report["active_generation"] = self.active_generation
            return report
        if generation > self.active_generation:
            self._refuse(at, generation, "future_generation")
            report["refused"].append({"reason": "future_generation"})
            report["action"] = "refused"
            return report

        verdict = classify(signal, moment, self.policy)
        verdict["exit_code"] = signal.get("exit_code")
        verdict["result_is_error"] = signal.get("result_is_error")
        self.last_verdict = verdict
        report["classification"] = verdict
        self.ended_generation = generation if verdict["ended_confirmed"] else None
        run = signal.get("run") or ""
        if run:
            self.active_run = run

        if self.closed:
            self._suppress(at, generation, "already_closed", "the work item is closed")
            report["action"] = "suppressed"
            report["suppressed"] = self.suppressed[before:]
            report["may_write"] = []
            return report

        if verdict["state"] == "completed":
            if run:
                self.active_run = run
            key = completed_key(self.work_item, generation)
            record = event(
                "completed", key, at, self.work_item, generation, "completed", verdict["reason"],
                "completed %s: generation %d delivered" % (self.work_item, generation),
                alert_message(verdict, verdict["note"]),
            )
            self.closed = True
            self.pending = None
            if self._once(record):
                self.completed.add(generation)
                report["events"].append(record)
            report["action"] = "completed"
            report["may_write"] = []
            report["suppressed"] = self.suppressed[before:]
            return report

        # A human stop is never taken over, whatever the process looks like.
        if verdict["explicit_stop"]:
            self.pending = None
            self._alert_first(signal, verdict, at, report)
            self._escalate(generation, "human_stopped", False, at,
                           verdict, report, output="a human stopped this work; it is not taken over")
            report["suppressed"] = self.suppressed[before:]
            report["action"] = "escalated" if report["escalation"] is not None else "suppressed"
            report["active_generation"] = self.active_generation
            return report

        if verdict["state"] == "running":
            if self.pending is not None and self.pending["from_generation"] == generation:
                self.pending = None
            report["action"] = "running"
            report["may_write"] = [(generation, self.may_write(generation))]
            report["suppressed"] = self.suppressed[before:]
            return report

        # A failure state: alert once for this execution instance, then decide.
        self._alert_first(signal, verdict, at, report)

        # A delivery that is proven while an error signal is present is a contradiction: alert,
        # ask a human, and never start a second writer over delivered work.
        if verdict["delivered"]:
            self.pending = None
            self._escalate(generation, "delivered_with_error", False, at, verdict, report,
                           output="delivery is proven but an error signal is present; a human decides")
            report["action"] = "escalated" if report["escalation"] is not None else "suppressed"
            report["active_generation"] = self.active_generation
            report["suppressed"] = self.suppressed[before:]
            return report

        if not verdict["ended_confirmed"]:
            if self.pending is not None and self.pending["from_generation"] == generation:
                self.pending = None
            reason = "process_still_alive" if verdict["pid_alive"] is True else "exit_unconfirmed"
            output = ("the old process is still alive; a live pid is never preempted"
                      if reason == "process_still_alive"
                      else "the old process is not confirmed ended; escalate only, never preempt")
            self._escalate(generation, reason, False, at, verdict, report, output=output)
            report["action"] = "escalated" if report["escalation"] is not None else "suppressed"
            report["active_generation"] = self.active_generation
            report["suppressed"] = self.suppressed[before:]
            return report

        if generation >= self.policy.max_generations:
            self.pending = None
            self._escalate(generation, "budget_exhausted", True, at, verdict, report,
                           output="generation budget of %d is spent; no further takeover"
                                  % self.policy.max_generations)
            report["action"] = "escalated" if report["escalation"] is not None else "suppressed"
            report["active_generation"] = self.active_generation
            report["suppressed"] = self.suppressed[before:]
            return report

        # Ended, within budget: schedule or take over after the backoff.
        fresh = self.pending is None or self.pending["from_generation"] != generation
        if fresh:
            due = fmt_time(moment + self.policy.backoff(generation))
            self.pending = {
                "from_generation": generation,
                "due_at": due,
                "first_seen_at": at,
                "state": verdict["state"],
                "ended_confirmed": True,
                "carried": carried_record(signal, verdict, ended_at=at),
            }
        report["suppressed"] = self.suppressed[before:]
        duplicate = any(entry["reason"] == "duplicate_failure" for entry in report["suppressed"])
        report["pending_takeover"] = self.pending_takeover()
        if report["escalation"] is not None:
            report["action"] = "escalated"
        elif report["alert"] is not None:
            report["action"] = "alerted_wait_backoff"
        elif duplicate:
            report["action"] = "suppressed"
        else:
            report["action"] = "wait_backoff"
        if moment >= parse_time(self.pending["due_at"]):
            taken = self.tick(moment)
            report["events"].extend(taken.get("events", []))
            for entry in taken.get("suppressed", []):
                self._suppress(entry["at"], entry["generation"], entry["reason"],
                               entry.get("detail", ""))
            if taken.get("takeover"):
                report["takeover"] = taken["takeover"]
                report["action"] = "take_over"
                report["pending_takeover"] = None
            elif taken.get("action") == "suppressed":
                report["action"] = "suppressed"
                report["pending_takeover"] = None
        report["active_generation"] = self.active_generation
        return report

    def _alert_first(self, signal: dict, verdict: dict, at: str, report: dict) -> None:
        generation = verdict["generation"]
        key = alert_key(self.work_item, generation)
        if generation in self.alerted or key in self.seen_keys:
            if generation not in self.alerted:
                self.alerted.add(generation)
            self._suppress(at, generation, "duplicate_failure",
                           "alert for %s was already emitted" % failure_key(self.work_item, generation))
            return
        note = verdict["note"]
        record = event(
            "alert", key, at, self.work_item, generation, verdict["state"], verdict["reason"],
            "executor lost: %s generation %d (%s)" % (
                self.work_item, generation, verdict["state"]),
            alert_message(verdict, note),
        )
        if self._once(record):
            self.alerted.add(generation)
            report["events"].append(record)
            report["alert"] = record
        else:
            self.alerted.add(generation)
            self._suppress(at, generation, "duplicate_failure",
                           "alert for %s was already emitted" % failure_key(self.work_item, generation))

    def _escalate(self, generation: int, reason: str, urgent: bool, at: str,
                  verdict: dict, report: dict, output: str) -> None:
        key = escalation_key(self.work_item, generation, reason)
        if key in self.seen_keys or (generation, reason) in self.escalated:
            self._suppress(at, generation, "duplicate_escalation", "escalation %s already emitted" % key)
            return
        title = "escalation: %s generation %d — %s" % (self.work_item, generation, reason)
        body = "executor %s generation %d: %s (%s) — %s" % (
            self.work_item, generation, verdict["state"], verdict["reason"], output)
        if verdict["note"]:
            body += " — " + verdict["note"]
        record = event("escalation", key, at, self.work_item, generation, verdict["state"],
                       reason, title, body, urgent=urgent, generation_state=verdict["state"])
        if self._once(record):
            self.escalated.add((generation, reason))
            report["events"].append(record)
            report["escalation"] = record


# --- persistent event log ---------------------------------------------------------------------

def dumps(value, pretty: bool = False) -> str:
    if pretty:
        return json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2) + "\n"
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


class EventLog:
    """An append-only JSONL event log, deduplicated on each event's `key` across restarts."""

    def __init__(self, path: str):
        self.path = path
        self.keys = set()
        self.events = []
        self._load()

    def _load(self) -> None:
        try:
            handle = open(self.path, "r", encoding="utf-8")
        except FileNotFoundError:
            return
        with handle:
            for line in handle:
                line = line.strip()
                if not line:
                    continue
                record = json.loads(line)
                self.events.append(record)
                if "key" in record:
                    self.keys.add(record["key"])

    def append(self, records) -> list:
        """Append every record whose key is new; return the records actually written."""
        written = []
        with open(self.path, "a", encoding="utf-8") as handle:
            for record in records:
                key = record.get("key")
                if key and key in self.keys:
                    continue
                if key:
                    self.keys.add(key)
                handle.write(dumps(record) + "\n")
                self.events.append(record)
                written.append(record)
        return written

    def of_kind(self, kind: str) -> list:
        return [record for record in self.events if record.get("kind") == kind]


def notify_payload(record: dict, engineer: str = "rec08", project: str = "rec08") -> dict:
    """What the engineer's notify command receives on stdin. Allow-listed fields, redacted."""
    return {
        "kind": record["kind"],
        "title": redact(record["title"]),
        "body": redact(record["message"]),
        "urgent": bool(record.get("urgent")),
        "engineer": engineer,
        "project": project,
        "task": record["work_item"],
        "request": record["key"],
        "at": record["at"],
        "key": record["key"],
        "generation": record["generation"],
    }
