#!/usr/bin/env python3
"""REC-07 (#427): the claim lease.

A claim on a work item is a declaration with a deadline, not a lock. This module is the
versioned shared event stream every carrier speaks (issue comment, PR comment, shared file,
local mirror) and the judge that reads it.

    judge(events, now, policy) -> what each work item is, who holds it, and why
    resume_check(report, executor, run, generation) -> may this actor still write?
    identify(report, executor, run) -> who holds it, in relation to me

The judge is a pure function. It reads no clock (the caller passes `now`), no environment, no
network and no file; the same events with the same `now` give the same bytes on any machine. It
orders events by the host's `seq`, never by the order they were handed in.

What it is not: a lock. A comment is where people arbitrate; the host that owns the thing being
written (a branch, a pull request, a file) is the one that has to check the generation before it
lets a write through. README.md, "集成边界", says what the host must guarantee.

Standard library only. Run the tests: python3 experiments/rec-07/tests/test_rec07.py
"""
from __future__ import annotations

import hashlib
import json
import re
from datetime import datetime, timedelta, timezone

SCHEMA = "harness.claim-lease/v1"
JUDGE_SCHEMA = "harness.claim-lease.judge/v1"
FENCE = "harness.claim-lease"

KINDS = ("claim", "renew", "release", "handoff", "note", "pr", "check")
# `open` is the absence of a claim (nobody holds it); the five the issue names describe a claim.
STATES = ("valid", "missing", "expired", "hijack_pr", "incomplete", "open")
SOURCES = ("issue_comment", "pr_comment", "shared_file", "local_mirror")
PR_ACTIONS = ("opened", "closed", "merged")
CHECK_RESULTS = ("gone", "alive")

DEFAULT_POLICY = {
    # The longest a claim may hold a work item in one stretch; a longer task renews.
    "max_ttl": "168h",
    # What a plain comment or a competing claim buys a past-due holder to renew.
    "probe_window": "2h",
    # The longest a past-due holder stays reclaimable-free when nobody asks at all.
    "missing_ceiling": "24h",
    # The longest a claim with incomplete evidence holds anything (harness lease default TTL).
    "incomplete_ttl": "8h",
}

GUIDANCE = {
    "valid": "The holder may write. Nobody else may claim, and a comment does not change that.",
    "missing": "The holder is past its own timeout. It may renew with its generation until "
               "the hold ends; nobody else may claim before then.",
    "expired": "Claimable: a structured claim with a generation above the counter wins, "
               "first in server order.",
    "hijack_pr": "An open pull request exists and no valid claim covers it. Claimable only as "
                 "a continuation: the claim must name the pull request in `pr`.",
    "incomplete": "The evidence is incomplete, so no write is granted. Re-declare with "
                  "executor, run, generation and timeout, or let it lapse.",
    "open": "Nobody holds it: a structured claim wins, first in server order.",
}


# --- time ------------------------------------------------------------------------------------

def parse_time(text) -> datetime:
    """An RFC 3339 moment with a zone, as UTC. Anything else is a ValueError."""
    if not isinstance(text, str) or not text.strip():
        raise ValueError("a time is a string like 2026-12-26T15:50:22Z")
    text = text.strip()
    if text.endswith(("Z", "z")):
        text = text[:-1] + "+00:00"
    moment = datetime.fromisoformat(text)
    if moment.tzinfo is None:
        raise ValueError("a time without a zone cannot be ordered: %r" % (text,))
    return moment.astimezone(timezone.utc)


def fmt_time(moment: datetime | None) -> str | None:
    if moment is None:
        return None
    moment = moment.astimezone(timezone.utc)
    if moment.microsecond:
        return moment.strftime("%Y-%m-%dT%H:%M:%S.%fZ")
    return moment.strftime("%Y-%m-%dT%H:%M:%SZ")


_DURATION = re.compile(r"(\d+)([smhd])")
_UNITS = {"s": 1, "m": 60, "h": 3600, "d": 86400}


def parse_duration(text: str) -> timedelta:
    """`90m`, `2h`, `1h30m`, `7d`: digits with a unit, nothing else."""
    if not isinstance(text, str) or not re.fullmatch(r"(?:\d+[smhd])+", text):
        raise ValueError("a duration is digits with s, m, h or d, like 90m or 1h30m: %r" % (text,))
    return timedelta(seconds=sum(int(n) * _UNITS[unit] for n, unit in _DURATION.findall(text)))


class Policy:
    """The four durations the judge needs. They are part of the protocol: a stream judged under
    another policy is another history."""

    def __init__(self, **durations):
        values = dict(DEFAULT_POLICY)
        for name, value in durations.items():
            if name not in DEFAULT_POLICY:
                raise ValueError("unknown policy key %r" % (name,))
            values[name] = value
        self.text = values
        self.max_ttl = parse_duration(values["max_ttl"])
        self.probe_window = parse_duration(values["probe_window"])
        self.missing_ceiling = parse_duration(values["missing_ceiling"])
        self.incomplete_ttl = parse_duration(values["incomplete_ttl"])

    def as_dict(self) -> dict:
        return dict(self.text)


# --- identity --------------------------------------------------------------------------------

_IDENTITY = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:-]{0,127}")
_PID = re.compile(r"[0-9]+")
_ANONYMOUS = ("anonymous", "anon")


def identity_problem(value) -> str | None:
    """Why this string cannot identify an executor or a run instance, or None when it can.

    A process id, a machine path and an account name are refused on purpose: two runs on one
    machine share the first two, and a shared account is the same for everybody.
    """
    if not isinstance(value, str) or not value.strip():
        return "missing"
    value = value.strip()
    if value.lower() in _ANONYMOUS:
        return "anonymous"
    if _PID.fullmatch(value):
        return "pid_like"
    if "/" in value or "\\" in value or value.startswith(("~", ".")):
        return "path_like"
    if "@" in value:
        return "account_like"
    if not _IDENTITY.fullmatch(value):
        return "malformed"
    return None


def is_generation(value) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value >= 1


def _pr_id(value) -> bool:
    """A pull request is named by an integer or a non-empty string, nothing else."""
    if isinstance(value, bool):
        return False
    if isinstance(value, int):
        return True
    return isinstance(value, str) and bool(value.strip())


def canonical(value) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _body(raw: dict) -> dict:
    """An event without its carrier and without its event id: two carriers that carry the same
    event agree on this, and a mirror that kept no event id is still recognised as its copy."""
    return {k: v for k, v in raw.items() if k not in ("source", "event_id")}


def _identity_reason(field: str, value) -> str | None:
    problem = identity_problem(value)
    if problem is None:
        return None
    if problem == "missing":
        return "missing_" + field
    if problem == "anonymous":
        return "anonymous_" + field
    return "%s_is_%s" % (field, problem)


# --- one event -------------------------------------------------------------------------------

class Event:
    """One record of the canonical stream, read defensively: a record nobody can place is kept
    as `off_stream` and never changes a state."""

    def __init__(self, raw: dict):
        self.raw = raw
        self.schema = raw.get("schema")
        self.work_item = raw.get("work_item")
        self.seq = raw.get("seq")
        self.kind = raw.get("kind")
        self.executor = raw.get("executor")
        self.run = raw.get("run")
        self.generation = raw.get("generation")
        self.new_generation = raw.get("new_generation")
        self.to_executor = raw.get("to_executor")
        self.to_run = raw.get("to_run")
        self.pr = raw.get("pr")
        self.action = raw.get("action")
        self.result = raw.get("result")
        self.authority = raw.get("authority")
        self.source = raw.get("source")
        self.at = None
        self.timeout = None
        self.off_stream = []
        if not isinstance(self.work_item, str) or not self.work_item.strip():
            self.off_stream.append("no_work_item")
        if not isinstance(self.seq, int) or isinstance(self.seq, bool) or self.seq < 0:
            self.off_stream.append("no_canonical_position")
        try:
            self.at = parse_time(raw.get("at"))
        except (ValueError, TypeError):
            self.off_stream.append("no_server_time")
        try:
            self.timeout = parse_time(raw.get("timeout"))
        except (ValueError, TypeError):
            self.timeout = None
        event_id = raw.get("event_id")
        self.content = hashlib.sha256(canonical(_body(raw)).encode("utf-8")).hexdigest()[:24]
        self.key = (event_id.strip() if isinstance(event_id, str) and event_id.strip()
                    else "sha256:" + self.content)

    def by(self) -> dict:
        return {"executor": self.executor if isinstance(self.executor, str) else "",
                "run": self.run if isinstance(self.run, str) else ""}


# --- the ledger of one work item -------------------------------------------------------------

class Ledger:
    def __init__(self, work_item: str, policy: Policy):
        self.work_item = work_item
        self.policy = policy
        self.counter = 0            # the highest generation ever accepted: the fence
        self.hold = None            # the claim in force
        self.pending: list[Event] = []   # claims that wait for the hold to end
        self.prs: dict = {}         # pull request id -> record
        self.trace: list[dict] = []
        self.warnings: list[str] = []
        self.holders: list[dict] = []
        self.last_end = None        # {"reason", "at"} of the last hold that ended
        self.last_change = None
        self.lapsed = None           # the generation of the last claim that ran out
        self.future = 0
        self._last_at = None

    # -- time --

    def advance_to(self, moment: datetime) -> None:
        """End a hold whose time is up, as of `moment`."""
        while self.hold is not None and self.hold["expired_at"] <= moment:
            self._end_hold(self.hold["expired_at"], "expired")

    def _end_hold(self, at: datetime, reason: str) -> None:
        if self.hold is not None and self.hold["complete"]:
            self.lapsed = self.hold["generation"] if reason != "released" else None
        self.hold = None
        self.last_end = {"reason": reason, "at": at}
        self.last_change = at
        self._resolve_pending(at)

    def _resolve_pending(self, at: datetime) -> None:
        waiting, self.pending = self.pending, []
        for index, ev in enumerate(waiting):
            accepted, hold, verdict, reasons, detail = self._try_claim(ev, at)
            self._trace(ev, verdict, reasons, detail, resolved_at=at)
            if accepted:
                self._install(hold)
                for other in waiting[index + 1:]:
                    self._trace(other, "lost_race", ["held_by_earlier_claim"],
                                {"holder_generation": hold["generation"]}, resolved_at=at)
                break

    def _install(self, hold: dict) -> None:
        self.hold = hold
        self.last_change = hold["since"]
        if hold["complete"]:
            self.counter = hold["generation"]
        self.holders.append({
            "executor": hold["executor"], "run": hold["run"],
            "generation": hold["generation"], "from": fmt_time(hold["since"]),
        })

    def _ask(self, at: datetime) -> bool:
        """A plain comment or a competing claim: a bounded check on the holder, never a transfer."""
        hold = self.hold
        if hold is None:
            return False
        if hold["asked_at"] is None:
            hold["asked_at"] = at
        if hold["complete"] and at < hold["deadline"]:
            return False  # a valid lease is not disturbed by being asked about
        if hold["probe_started_at"] is not None:
            return False
        hold["probe_started_at"] = at
        hold["probe_deadline"] = at + self.policy.probe_window
        hold["expired_at"] = min(hold["expired_at"], hold["probe_deadline"])
        return True

    # -- claims --

    def _claim_problems(self, ev: Event, at: datetime) -> list[str]:
        problems = []
        if ev.schema != SCHEMA:
            problems.append("unsupported_schema")
        for field in ("executor", "run"):
            reason = _identity_reason(field, getattr(ev, field))
            if reason:
                problems.append(reason)
        if not is_generation(ev.generation):
            problems.append("missing_generation")
        if ev.timeout is None:
            problems.append("missing_timeout")
        elif ev.timeout <= at:
            problems.append("timeout_not_after_event")
        return problems

    def _unacknowledged(self, ev: Event) -> list:
        """Pull requests this claim has to name: open or merged ones that existed when the claim
        was written and that the claimant's executor did not produce. One opened after the claim
        was written is reported to the next holder, not held against a claim that never saw it."""
        own = identity_problem(ev.executor) is None
        need = []
        for record in self.prs.values():
            if record["state"] not in ("open", "merged") or record["opened_at"] > ev.at:
                continue
            if own and record["executor"] and record["executor"] == ev.executor:
                continue
            need.append(record)
        return need

    def _claim_refusals(self, ev: Event) -> list[str]:
        reasons = []
        if is_generation(ev.generation) and ev.generation <= self.counter:
            reasons.append("stale_generation")
        named = ev.pr
        if not _pr_id(named):
            named = None
        if named is not None and named not in self.prs:
            reasons.append("unknown_pr")
            return reasons
        need = self._unacknowledged(ev)
        if need and named is None:
            reasons.append("open_pr_not_acknowledged" if any(r["state"] == "open" for r in need)
                           else "merged_pr_not_acknowledged")
        elif need and named is not None and all(r["pr"] != named for r in need):
            reasons.append("open_pr_not_acknowledged" if any(r["state"] == "open" for r in need)
                           else "merged_pr_not_acknowledged")
        return reasons

    def _try_claim(self, ev: Event, at: datetime):
        """(accepted?, the hold, verdict, reasons, detail) for a claim that is not held back."""
        refusals = self._claim_refusals(ev)
        if refusals:
            return False, None, "refused", refusals, {}
        problems = self._claim_problems(ev, at)
        detail = {}
        if not problems:
            deadline = ev.timeout
            if deadline > at + self.policy.max_ttl:
                deadline = at + self.policy.max_ttl
                detail["timeout_capped"] = True
            hold = self._new_hold(ev.executor, ev.run, ev.generation, deadline, at, ev.key, True, [])
        else:
            deadline = at + self.policy.incomplete_ttl
            if ev.timeout is not None and ev.timeout > at:
                deadline = min(deadline, ev.timeout)
            hold = self._new_hold(
                ev.executor if isinstance(ev.executor, str) else "",
                ev.run if isinstance(ev.run, str) else "",
                None, deadline, at, ev.key, False, problems)
        return True, hold, ("accepted" if not problems else "incomplete"), problems, detail

    def _new_hold(self, executor, run, generation, deadline, at, origin, complete, problems) -> dict:
        return {
            "executor": executor, "run": run, "generation": generation,
            "deadline": deadline,
            "expired_at": deadline + self.policy.missing_ceiling if complete else deadline,
            "since": at, "origin": origin, "complete": complete, "problems": list(problems),
            "probe_started_at": None, "probe_deadline": None, "asked_at": None,
            "renewals": 0, "capped": False,
        }

    # -- events --

    def apply(self, ev: Event) -> None:
        if self._last_at is not None and ev.at < self._last_at:
            self.warnings.append("non_monotonic_time at seq %s" % ev.seq)
        self._last_at = ev.at
        handler = getattr(self, "_on_" + (ev.kind if isinstance(ev.kind, str) else ""), None)
        if handler is None:
            self._trace(ev, "ignored", ["unknown_kind"], {})
        else:
            handler(ev)

    def _on_note(self, ev: Event) -> None:
        triggered = self._ask(ev.at)
        self._trace(ev, "noted", [], {"triggered_probe": triggered,
                                      "grants_ownership": False})

    def _on_check(self, ev: Event) -> None:
        """A check is evidence about the holder. Only the host's own record ends a hold; what a
        comment says about one is a plain comment: it asks, it does not decide."""
        if ev.authority != "host" or ev.result not in CHECK_RESULTS:
            reason = ("check_without_host_authority" if ev.authority != "host"
                      else "invalid_check_result")
            triggered = self._ask(ev.at)
            self._trace(ev, "untrusted", [reason], {"triggered_probe": triggered})
            return
        hold = self.hold
        if hold is None:
            subject = False
        elif hold["complete"]:
            subject = ev.executor == hold["executor"] and ev.run == hold["run"]
        else:
            # An incomplete claim has no executor to name; a run instance is enough to aim at.
            subject = bool(hold["run"]) and ev.run == hold["run"] and (
                not ev.executor or ev.executor == hold["executor"])
        if not subject:
            self._trace(ev, "not_applicable", ["subject_is_not_the_holder"], {})
            return
        if ev.result == "gone":
            produced = [r for r in self.prs.values()
                        if r["executor"] == hold["executor"]
                        and (not r["run"] or r["run"] == hold["run"])
                        and r["state"] in ("open", "merged")]
            detail = {"subject_generation": hold["generation"]}
            if produced:
                detail["contradicted_by_pr"] = sorted(str(r["pr"]) for r in produced)
                self.warnings.append(
                    "check says the holder is gone, but the stream holds a pull request of that "
                    "holder (%s) that is open or merged"
                    % ", ".join(detail["contradicted_by_pr"]))
            self._trace(ev, "holder_confirmed_gone", [], detail)
            self._end_hold(ev.at, "checked_gone")
            return
        hold["probe_started_at"] = None
        hold["probe_deadline"] = None
        hold["expired_at"] = hold["deadline"] + (
            self.policy.missing_ceiling if hold["complete"] else timedelta(0))
        self._trace(ev, "holder_confirmed_alive", [], {"subject_generation": hold["generation"]})

    def _on_claim(self, ev: Event) -> None:
        hold = self.hold
        if hold is None:
            accepted, new_hold, verdict, reasons, detail = self._try_claim(ev, ev.at)
            self._trace(ev, verdict, reasons, detail)
            if accepted:
                self._install(new_hold)
            return
        if hold["complete"] and ev.at < hold["deadline"]:
            if ev.executor == hold["executor"] and ev.run == hold["run"]:
                verdict, reasons = "duplicate_claim", ["already_the_holder"]
            elif ev.executor == hold["executor"]:
                verdict, reasons = "held_by_own_other_run", ["new_instance_cannot_inherit"]
            else:
                verdict, reasons = "lost_race", ["held_by_valid_lease"]
            if is_generation(ev.generation) and ev.generation <= self.counter:
                reasons = reasons + ["stale_generation"]  # it could not have won either way
            self._trace(ev, verdict, reasons, {"holder_generation": hold["generation"]})
            return
        self.pending.append(ev)
        triggered = self._ask(ev.at)
        self._trace(ev, "pending_probe", ["held_by_a_claim_not_yet_reclaimable"],
                    {"triggered_probe": triggered})

    def _holder_refusal(self, ev: Event, self_handoff: bool = False) -> list[str]:
        """Why `ev` is not the holder of the claim in force, or [] when it is."""
        hold = self.hold
        if hold is None:
            if (self.last_end is not None and self.last_end["reason"] != "released"
                    and is_generation(ev.generation) and ev.generation == self.lapsed):
                return ["lease_expired"]
            return ["no_lease"]
        if not hold["complete"]:
            return ["incomplete_lease"]
        if ev.at >= hold["expired_at"]:
            return ["lease_expired"]
        if not is_generation(ev.generation) or ev.generation != hold["generation"]:
            return ["generation_mismatch"]
        if ev.executor != hold["executor"]:
            return ["not_holder"]
        if ev.run != hold["run"]:
            # The executor's own new run may hand the claim on to itself, and only to itself.
            if not (self_handoff and ev.to_executor == ev.executor and ev.to_run == ev.run):
                return ["run_mismatch"]
        return []

    def _on_renew(self, ev: Event) -> None:
        reasons = self._holder_refusal(ev)
        if not reasons and (ev.timeout is None or ev.timeout <= ev.at):
            reasons = ["incomplete_event"]
        if reasons:
            self._trace(ev, "refused", reasons, {})
            return
        hold = self.hold
        deadline = ev.timeout
        detail = {"generation": hold["generation"]}
        if deadline > ev.at + self.policy.max_ttl:
            deadline = ev.at + self.policy.max_ttl
            detail["timeout_capped"] = True
        hold["deadline"] = deadline
        hold["expired_at"] = deadline + self.policy.missing_ceiling
        hold["probe_started_at"] = None
        hold["probe_deadline"] = None
        hold["renewals"] += 1
        hold["origin"] = ev.key
        self.last_change = ev.at
        self._trace(ev, "renewed", [], detail)

    def _on_release(self, ev: Event) -> None:
        reasons = self._holder_refusal(ev)
        if reasons:
            self._trace(ev, "refused", reasons, {})
            return
        generation = self.hold["generation"]
        self._trace(ev, "released", [], {"generation": generation})
        self._end_hold(ev.at, "released")

    def _on_handoff(self, ev: Event) -> None:
        reasons = self._holder_refusal(ev, self_handoff=True)
        if not reasons:
            reasons = [r for r in (_identity_reason("to_executor", ev.to_executor),
                                   _identity_reason("to_run", ev.to_run)) if r]
            if reasons:
                reasons = ["missing_handoff_target"]
        if not reasons and (not is_generation(ev.new_generation)
                            or ev.new_generation <= self.counter):
            reasons = ["bad_new_generation"]
        if not reasons and (ev.timeout is None or ev.timeout <= ev.at):
            reasons = ["incomplete_event"]
        if reasons:
            self._trace(ev, "refused", reasons, {})
            return
        hold = self.hold
        deadline = ev.timeout
        detail = {"from_generation": hold["generation"], "to_generation": ev.new_generation,
                  "self_handoff": ev.to_executor == hold["executor"] and ev.to_run != hold["run"]}
        if deadline > ev.at + self.policy.max_ttl:
            deadline = ev.at + self.policy.max_ttl
            detail["timeout_capped"] = True
        self._trace(ev, "handed_off", [], detail)
        new_hold = self._new_hold(ev.to_executor, ev.to_run, ev.new_generation, deadline, ev.at,
                                  ev.key, True, [])
        self._install(new_hold)

    def _on_pr(self, ev: Event) -> None:
        if not _pr_id(ev.pr) or ev.action not in PR_ACTIONS:
            self._trace(ev, "refused", ["invalid_pr_event"], {})
            return
        record = self.prs.get(ev.pr)
        if record is None:
            record = {"pr": ev.pr, "state": "open", "executor": "", "run": "",
                      "opened_at": ev.at, "closed_at": None, "merged_at": None}
        if ev.action == "opened":
            record["state"] = "open"
            record["opened_at"] = ev.at
            record["closed_at"] = None
            record["merged_at"] = None
            if identity_problem(ev.executor) is None:
                record["executor"] = ev.executor
                record["run"] = ev.run if identity_problem(ev.run) is None else ""
        elif ev.action == "closed":
            if record["state"] != "merged":
                record["state"] = "closed"
                record["closed_at"] = ev.at
        else:
            record["state"] = "merged"
            record["merged_at"] = ev.at
        self.prs[ev.pr] = record
        self._trace(ev, "pr_" + ev.action, [], {"pr": ev.pr})

    # -- what is true now --

    def _trace(self, ev: Event, verdict: str, reasons: list[str], detail: dict,
               resolved_at: datetime | None = None) -> None:
        entry = {
            "seq": ev.seq, "at": fmt_time(ev.at), "kind": ev.kind, "event": ev.key,
            "source": ev.source, "by": ev.by(), "verdict": verdict, "reasons": sorted(reasons),
        }
        if detail:
            entry["detail"] = detail
        if resolved_at is not None:
            entry["resolved_at"] = fmt_time(resolved_at)
        self.trace.append(entry)

    def report(self, now: datetime) -> dict:
        hold = self.hold
        open_prs = sorted((r for r in self.prs.values() if r["state"] == "open"),
                          key=lambda r: (r["opened_at"], str(r["pr"])))
        merged_prs = sorted((r for r in self.prs.values() if r["state"] == "merged"),
                            key=lambda r: (r["merged_at"], str(r["pr"])))
        holder = None
        if hold is not None:
            holder = {
                "executor": hold["executor"], "run": hold["run"],
                "generation": hold["generation"], "since": fmt_time(hold["since"]),
                "deadline": fmt_time(hold["deadline"]), "ends_at": fmt_time(hold["expired_at"]),
                "renewals": hold["renewals"], "complete": hold["complete"],
            }
            if hold["problems"]:
                holder["problems"] = sorted(hold["problems"])
            if hold["probe_started_at"] is not None:
                holder["probe"] = {"started_at": fmt_time(hold["probe_started_at"]),
                                   "deadline": fmt_time(hold["probe_deadline"])}
            if hold["asked_at"] is not None:
                holder["asked_at"] = fmt_time(hold["asked_at"])
        if hold is not None and hold["complete"]:
            if now < hold["deadline"]:
                state, since, next_at = "valid", hold["since"], hold["deadline"]
            else:
                state, since, next_at = "missing", hold["deadline"], hold["expired_at"]
        elif hold is not None:
            state, since, next_at = "incomplete", hold["since"], hold["expired_at"]
        elif open_prs:
            state, since, next_at = "hijack_pr", self._end_or(now, open_prs), None
        elif self.last_end is not None and self.last_end["reason"] != "released":
            state, since, next_at = "expired", self.last_end["at"], None
        else:
            state, since, next_at = "open", self.last_change, None
        covered = []
        if hold is not None:
            covered = [r["pr"] for r in open_prs
                       if r["executor"] and r["executor"] == hold["executor"]]
        return {
            "work_item": self.work_item,
            "state": state,
            "state_since": fmt_time(since),
            "next_change_at": fmt_time(next_at),
            "generation": self.counter,
            "holder": holder,
            "may_write": ([{"executor": hold["executor"], "run": hold["run"],
                            "generation": hold["generation"]}] if state == "valid" else []),
            "open_prs": [self._pr_out(r, covered) for r in open_prs],
            "merged_prs": [self._pr_out(r, covered) for r in merged_prs],
            "last_end": ({"reason": self.last_end["reason"], "at": fmt_time(self.last_end["at"])}
                         if self.last_end else None),
            "pending_claims": len(self.pending),
            "holders": list(self.holders),
            "guidance": GUIDANCE[state],
            "trace": list(self.trace),
            "warnings": sorted(set(self.warnings)),
            "future_events": self.future,
        }

    def _end_or(self, now: datetime, open_prs: list) -> datetime:
        opened = min(r["opened_at"] for r in open_prs)
        if self.last_end is None:
            return opened
        return max(opened, self.last_end["at"])

    @staticmethod
    def _pr_out(record: dict, covered: list) -> dict:
        return {"pr": record["pr"], "executor": record["executor"], "run": record["run"],
                "opened_at": fmt_time(record["opened_at"]),
                "covered_by_holder": record["pr"] in covered}


# --- the judge -------------------------------------------------------------------------------

def judge(events, now, policy: Policy | None = None) -> dict:
    """Every work item's state, from the canonical stream of each, as of `now`.

    `events` is any iterable of records in any order and from any carrier; copies of one event
    (the same `event_id`, or the same content) are one event. A record the host did not place
    (no `work_item`, no `seq`, no `at`) is not part of any stream and changes nothing.
    """
    if policy is None:
        policy = Policy()
    elif isinstance(policy, dict):
        policy = Policy(**policy)
    now = parse_time(now)
    grouped: dict[str, dict[str, Event]] = {}
    by_content: dict[tuple, str] = {}
    ignored: list[dict] = []
    warnings: list[str] = []
    for raw in events:
        if not isinstance(raw, dict):
            ignored.append({"event": None, "work_item": None, "reasons": ["not_an_object"]})
            continue
        ev = Event(raw)
        if ev.off_stream:
            ignored.append({"event": ev.key, "work_item": ev.work_item,
                            "reasons": sorted(ev.off_stream)})
            continue
        bucket = grouped.setdefault(ev.work_item, {})
        first = bucket.get(ev.key)
        if first is None:
            first = bucket.get(by_content.get((ev.work_item, ev.content), ""))
        if first is None:
            bucket[ev.key] = ev
            by_content[(ev.work_item, ev.content)] = ev.key
            continue
        named = not first.key.startswith("sha256:") and not ev.key.startswith("sha256:")
        if _body(first.raw) != _body(ev.raw) or (named and first.key != ev.key):
            warnings.append("%s: copies of event %s disagree; the earliest in server order is used"
                            % (ev.work_item, ev.key))
        if (ev.seq, ev.at, ev.key) < (first.seq, first.at, first.key):
            del bucket[first.key]
            bucket[ev.key] = ev
            by_content[(ev.work_item, ev.content)] = ev.key
    items = {}
    for work_item in sorted(grouped):
        ledger = Ledger(work_item, policy)
        visible = []
        for ev in grouped[work_item].values():
            if ev.at <= now:
                visible.append(ev)
            else:
                ledger.future += 1
        visible.sort(key=lambda e: (e.seq, e.at, e.key))
        positions: dict[int, int] = {}
        for ev in visible:
            positions[ev.seq] = positions.get(ev.seq, 0) + 1
        for seq in sorted(n for n, count in positions.items() if count > 1):
            ledger.warnings.append(
                "%d records share position %d: their order is decided by the record's own key, "
                "not by the host" % (positions[seq], seq))
        for ev in visible:
            ledger.advance_to(ev.at)
            ledger.apply(ev)
        ledger.advance_to(now)
        items[work_item] = ledger.report(now)
    return {
        "schema": JUDGE_SCHEMA,
        "now": fmt_time(now),
        "policy": policy.as_dict(),
        "items": items,
        "ignored": sorted(ignored, key=lambda r: (str(r["work_item"]), str(r["event"]))),
        "warnings": sorted(set(warnings)),
    }


def item(judgment: dict, work_item: str) -> dict:
    return judgment["items"][work_item]


def _verdict(report: dict, verdict: str, reason: str | None, action: str, **extra) -> dict:
    out = {"work_item": report["work_item"], "state": report["state"], "verdict": verdict,
           "reason": reason, "required_action": action,
           "lease_generation": report["holder"]["generation"] if report["holder"] else None,
           "counter": report["generation"]}
    out.update(extra)
    return out


def resume_check(report: dict, executor: str, run: str, generation) -> dict:
    """May this actor, that believes it holds `generation`, still write to the work item?

    The answer is a verdict for the host to enforce, not an enforcement: the judge cannot stop a
    `git push`. `write_refused` names what has to happen instead (renew, handoff, re-claim).
    """
    hold = report["holder"]
    if hold is not None and not hold["complete"]:
        return _verdict(report, "write_refused", "evidence_incomplete",
                        "re-declare the claim with executor, run, generation and timeout")
    if hold is None:
        if is_generation(generation) and generation <= report["generation"]:
            return _verdict(report, "write_refused", "lease_ended",
                            "claim again with a generation above the counter")
        return _verdict(report, "write_refused", "never_held", "claim the work item")
    mine = hold["executor"] == executor and hold["run"] == run
    if not mine:
        if hold["executor"] == executor:
            if is_generation(generation) and generation < hold["generation"]:
                return _verdict(report, "write_refused", "superseded_by_own_newer_run",
                                "stop writing; the work item was handed on")
            return _verdict(report, "write_refused", "new_instance_cannot_inherit",
                            "hand off from the old run to this one, or claim when the item is "
                            "claimable")
        if is_generation(generation) and generation < hold["generation"]:
            return _verdict(report, "write_refused", "superseded",
                            "stop writing; ask the holder for a handoff or wait for the claim "
                            "to lapse and claim again")
        return _verdict(report, "write_refused", "held_by_other",
                        "ask the holder for a handoff, or wait for the claim to lapse")
    if not is_generation(generation) or generation != hold["generation"]:
        return _verdict(report, "write_refused", "generation_mismatch",
                        "check the lease generation and use the current one")
    if report["state"] == "missing":
        return _verdict(report, "write_refused", "lease_past_due",
                        "renew with this generation before the hold ends")
    return _verdict(report, "write_allowed", None, "none")


def identify(report: dict, executor: str, run: str) -> dict:
    """Who holds the work item, in relation to me: my own current run, my own old instance, my
    own newer instance, somebody else, a holder with no usable executor id, or nobody.

    The relation is about identity only. `may_write` is false unless the claim is also complete
    and valid: a holder that named itself without a generation or a timeout is still the holder,
    and still may not write."""
    hold = report["holder"]
    if hold is None:
        relation = "unowned"
    elif identity_problem(hold["executor"]) is not None:
        relation = "anonymous"
    elif hold["executor"] != executor:
        relation = "other"
    elif hold["run"] == run:
        relation = "self_current"
    else:
        held_before = any(h["executor"] == executor and h["run"] == run for h in report["holders"])
        relation = "self_old_instance" if held_before else "self_new_instance"
    return {
        "work_item": report["work_item"], "relation": relation, "state": report["state"],
        "holder": ({"executor": hold["executor"], "run": hold["run"],
                    "generation": hold["generation"]} if hold else None),
        "may_write": relation == "self_current" and report["state"] == "valid",
    }


# --- carriers --------------------------------------------------------------------------------

_BLOCK = re.compile(r"```" + re.escape(FENCE) + r"[ \t]*\n(.*?)^```[ \t]*$", re.S | re.M)


def render_comment(event: dict, text: str = "") -> str:
    """The comment a carrier posts for one event: the same JSON every other carrier speaks."""
    body = json.dumps(event, sort_keys=True, ensure_ascii=False, indent=2)
    head = (text.rstrip() + "\n\n") if text.strip() else ""
    return head + "```" + FENCE + "\n" + body + "\n```\n"


def comment_events(text: str, work_item: str, seq: int, at: str, source: str = "issue_comment",
                   event_id: str | None = None) -> list[dict]:
    """What a comment on `work_item` adds to the canonical stream.

    The host places every record: it fills `work_item`, `seq` (one position per record, in the
    order they appear) and `at` (the server's clock). A block that names another work item is
    dropped. Plain text is one `note`: it asks, it never claims.
    """
    text = text or ""
    out: list[dict] = []
    position = seq
    for block in _BLOCK.findall(text):
        try:
            body = json.loads(block)
        except ValueError:
            body = None
        if not isinstance(body, dict) or body.get("work_item") not in (None, work_item):
            continue
        record = dict(body)
        record.update({"work_item": work_item, "seq": position, "at": at, "source": source})
        if event_id:
            record["event_id"] = "%s#%d" % (event_id, position - seq + 1)
        out.append(record)
        position += 1
    plain = _BLOCK.sub("", text).strip()
    if plain or not out:
        record = {"schema": SCHEMA, "kind": "note", "work_item": work_item, "seq": position,
                  "at": at, "source": source, "text": plain[:2000]}
        if event_id:
            record["event_id"] = "%s#note" % event_id
        out.append(record)
    return out


def read_jsonl(path) -> list[dict]:
    """A shared file or a local mirror: one event per line."""
    records = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                records.append(json.loads(line))
    return records


def dumps(value) -> str:
    """The judge's output, byte for byte: sorted keys, one trailing newline."""
    return json.dumps(value, sort_keys=True, ensure_ascii=False, indent=2) + "\n"
