#!/usr/bin/env python3
"""REC-03 (#421): decide the delivery stage from the business result.

Offline, read-only, fixed clock. The decision is a pure function of an ordered event stream and
the pinned protocol: nothing here reads the wall clock, the network, a real home or any product
code, and nothing is written. Standard library only.

Five stages, each proven by its own kind of event, each bound to the commit in force:

    implemented  ->  merged  ->  deployed  ->  scenario_verified  ->  outcome_credential

`recommend_completion` is true only when all five are proven at once. A rollback clears all five
and retires the commit, so no proof about it can be revived; the audit history keeps every event
either way.

Run: python3 -B experiments/rec-03/replay.py
"""
from __future__ import annotations

import hashlib
import json
import re

EVENT_SCHEMA = "rec03.event/v1"
DECISION_SCHEMA = "rec03.decision/v1"
IMPLEMENTATION = "rec03-stages/v1"

STAGES = ("implemented", "merged", "deployed", "scenario_verified", "outcome_credential")
#: What has to be proven before a stage can be proven. `implemented` starts the chain.
PREREQUISITE = {
    "implemented": None,
    "merged": "implemented",
    "deployed": "merged",
    "scenario_verified": "deployed",
    "outcome_credential": "scenario_verified",
}
KINDS = STAGES + ("rollback",)

#: Fields every event carries, whatever its kind.
BASE_FIELDS = ("seq", "kind", "task", "at", "action_key")
#: Fields each kind needs before it can be read at all.
KIND_FIELDS = {
    "implemented": ("commit", "branch"),
    "merged": ("pr", "commit"),
    "deployed": ("environment", "revision"),
    "scenario_verified": ("scenario", "revision", "environment", "passed", "run"),
    "outcome_credential": ("credential", "revision", "environment"),
    "rollback": ("id",),
}

STAMP = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

# Stream-level: the replay refuses to say anything about a stream it cannot read in order.
STREAM_MISSING_EVENT = "missing_event"
STREAM_OUT_OF_ORDER = "out_of_order"
STREAM_DUPLICATE_SEQ = "duplicate_seq"
STREAM_MALFORMED_SEQ = "malformed_seq"
# Event-level: the event stays in the audit history and proves nothing.
REJECT_MALFORMED = "malformed"
REJECT_WRONG_TASK = "wrong_task"
REJECT_AFTER_AS_OF = "after_as_of"
REJECT_KEY_MISMATCH = "action_key_mismatch"
REJECT_DUPLICATE_KEY = "duplicate_action_key"
REJECT_UNKNOWN_KIND = "unknown_kind"
REJECT_PREREQUISITE = "prerequisite_not_proven"
REJECT_STALE = "stale_reference"
REJECT_WRONG_ENV = "wrong_environment"
REJECT_UNKNOWN_SCENARIO = "unknown_scenario"
REJECT_BAD_CREDENTIAL = "bad_credential"
# Accepted, but proves nothing on its own.
NOTE_NOT_PASSED = "scenario_not_passed"
NOTE_PARTIAL = "partial_scenario_coverage"
NOTE_ROLLBACK = "rollback"
#: Why a stage that was proven stopped being proven.
NOTE_REGRESSION = "scenario_regression"


def canonical(value) -> str:
    """The one spelling of a value that a digest is taken over."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def digest(value) -> str:
    return hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()


def _text(event, field):
    value = event.get(field)
    return value if isinstance(value, str) else ""


def subject(kind, event) -> str:
    """What tells two events of one kind apart: the part of the content the action key is made of."""
    if kind == "implemented":
        return "%s@%s" % (_text(event, "branch"), _text(event, "commit"))
    if kind == "merged":
        return _text(event, "pr")
    if kind == "deployed":
        return "%s/%s" % (_text(event, "environment"), _text(event, "revision"))
    if kind == "scenario_verified":
        return "%s@%s#%s" % (_text(event, "scenario"), _text(event, "revision"), event.get("run", ""))
    if kind == "outcome_credential":
        credential = event.get("credential")
        if isinstance(credential, dict):
            return "%s:%s" % (_text(credential, "kind"), _text(credential, "value"))
        return ""
    if kind == "rollback":
        return _text(event, "id")
    return ""


def action_key(task, kind, event) -> str:
    """The stable key a host dedups by: a function of the event's own content, nothing else."""
    return "rec03:%s:%s:%s" % (task, kind, subject(kind, event))


# --- the protocol ---------------------------------------------------------------------------


def load_protocol(path) -> dict:
    with open(path, encoding="utf-8") as handle:
        protocol = json.load(handle)
    missing = [key for key in ("task", "as_of", "stages", "required_environment",
                               "required_scenarios", "credential") if key not in protocol]
    if missing:
        raise ValueError("protocol is missing %s" % ", ".join(missing))
    if tuple(protocol["stages"]) != STAGES:
        raise ValueError("protocol stages %r are not the five this implementation knows" % (protocol["stages"],))
    if not STAMP.match(protocol["as_of"]):
        raise ValueError("protocol as_of is not a fixed UTC stamp")
    if not protocol["required_scenarios"]:
        raise ValueError("protocol requires no scenario: nothing could be verified")
    return protocol


# --- reading a stream -----------------------------------------------------------------------


def parse_events(text: str) -> list:
    """A JSON array, one JSON object, or JSON Lines: the three shapes a host writes."""
    stripped = text.strip()
    if not stripped:
        return []
    if stripped[0] in "[{":
        try:
            loaded = json.loads(stripped)
        except ValueError:
            loaded = None
        if isinstance(loaded, list):
            return loaded
        if isinstance(loaded, dict):
            return [loaded]
    events = []
    for number, line in enumerate(stripped.splitlines(), start=1):
        if not line.strip():
            continue
        try:
            events.append(json.loads(line))
        except ValueError as error:
            raise ValueError("line %d is not JSON: %s" % (number, error))
    return events


def stream_rejections(events) -> list:
    """What is wrong with the order of a stream, before any event is read for what it says.

    A stream that lost an event, repeated a position or ran backwards is refused whole: the
    replay cannot know what sat in the gap, and a rollback may have.
    """
    problems = []
    expected = 1
    seen = set()
    last_at = None
    for index, event in enumerate(events):
        where = {"index": index}
        if not isinstance(event, dict):
            problems.append(dict(where, reason=STREAM_MALFORMED_SEQ, detail="not an object"))
            continue
        seq = event.get("seq")
        if not isinstance(seq, int) or isinstance(seq, bool) or seq < 1:
            problems.append(dict(where, reason=STREAM_MALFORMED_SEQ,
                                 detail="seq %r is not a positive integer" % (seq,)))
            continue
        where["seq"] = seq
        if seq in seen:
            problems.append(dict(where, reason=STREAM_DUPLICATE_SEQ,
                                 detail="seq %d is carried twice" % seq))
            continue
        seen.add(seq)
        if seq < expected:
            problems.append(dict(where, reason=STREAM_OUT_OF_ORDER,
                                 detail="seq %d follows seq %d" % (seq, expected - 1)))
        elif seq > expected:
            problems.append(dict(where, reason=STREAM_MISSING_EVENT,
                                 detail="seq %d..%d never arrived" % (expected, seq - 1)))
            expected = seq
        expected = max(expected, seq + 1)
        at = event.get("at")
        if isinstance(at, str) and STAMP.match(at):
            if last_at is not None and at < last_at:
                problems.append(dict(where, reason=STREAM_OUT_OF_ORDER,
                                     detail="at %s follows %s" % (at, last_at)))
            last_at = max(last_at, at) if last_at else at
    return problems


# --- the state ------------------------------------------------------------------------------


def _stage(status="unproven"):
    return {"status": status, "proof": None, "rejections": [], "reset": None, "scenarios": {}}


def empty_state():
    return {
        "stages": {name: _stage() for name in STAGES},
        "commit": None,
        "retired": [],
        "rollbacks": [],
        "keys": set(),
    }


def _blocked_by(state, name):
    """The nearest stage above this one that is not proven: what a reader has to fix first."""
    above = PREREQUISITE[name]
    while above is not None:
        if state["stages"][above]["status"] != "proven":
            return above
        above = PREREQUISITE[above]
    return None


def _proof(event, **extra):
    proof = {"seq": event["seq"], "action_key": event["action_key"], "at": event["at"]}
    proof.update(extra)
    return proof


def _clear(state, names, by, event, scenarios=False):
    """Take a stage back to unproven and say why. The audit keeps what proved it.

    `scenarios` is true when the records themselves are void (a rollback, a new commit); a scenario
    that merely stopped holding keeps its records, so a reader can see which run failed.
    """
    for name in names:
        stage = state["stages"][name]
        stage["status"] = "unproven"
        stage["proof"] = None
        stage["reset"] = {"by": by, "seq": event["seq"], "at": event["at"]}
        if scenarios:
            stage["scenarios"] = {}


def _reject(state, kind, event, reason, detail):
    if kind in state["stages"]:
        state["stages"][kind]["rejections"].append(
            {"seq": event.get("seq"), "action_key": event.get("action_key"), "reason": reason, "detail": detail})
    return {"outcome": "rejected", "proves": False, "reason": reason, "detail": detail}


# --- one event ------------------------------------------------------------------------------


def _malformed(event, kind):
    """Why an event cannot be read at all, or None when it can."""
    for field in BASE_FIELDS:
        if field not in event:
            return "no %s" % field
    if not isinstance(event.get("seq"), int) or isinstance(event.get("seq"), bool):
        return "seq is not an integer"
    for field in ("kind", "task", "at", "action_key"):
        if not isinstance(event.get(field), str) or not event[field]:
            return "%s is not a non-empty string" % field
    if not STAMP.match(event["at"]):
        return "at %r is not a fixed UTC stamp" % (event["at"],)
    if kind not in KINDS:
        return None
    for field in KIND_FIELDS[kind]:
        if field not in event:
            return "no %s" % field
    if kind == "scenario_verified":
        if not isinstance(event["passed"], bool):
            return "passed is not true or false"
        run = event["run"]
        if not isinstance(run, int) or isinstance(run, bool) or run < 1:
            return "run %r is not a positive integer" % (run,)
    if kind == "outcome_credential" and not isinstance(event["credential"], dict):
        return "credential is not an object"
    for field in ("commit", "branch", "pr", "environment", "revision", "scenario", "id"):
        if field in event:
            if not isinstance(event[field], str):
                return "%s is not a string" % field
            if not event[field]:
                return "%s is empty" % field
    return None


def _credential_problem(event, protocol):
    credential = event.get("credential")
    if not isinstance(credential, dict):
        return "credential is not an object"
    kind = credential.get("kind")
    value = credential.get("value")
    if kind not in protocol["credential"]["kinds"]:
        return "credential kind %r is not one this protocol names" % (kind,)
    if not isinstance(value, str) or not value:
        return "credential value is not a non-empty string"
    prefix = protocol["credential"]["synthetic_prefix"]
    if not value.startswith(prefix):
        return "credential value does not carry the synthetic prefix %s" % prefix
    if any(character.isspace() for character in value):
        return "credential value carries white space"
    return None


def apply_event(state, event, protocol):
    """One event against the state: what it did, and whether it proved its stage."""
    kind = event.get("kind") if isinstance(event.get("kind"), str) else ""
    if kind not in KINDS:
        return _reject(state, kind, event, REJECT_UNKNOWN_KIND, "kind %r is not one this implementation knows" % (kind,))
    problem = _malformed(event, kind)
    if problem:
        return _reject(state, kind, event, REJECT_MALFORMED, problem)
    if event["task"] != protocol["task"]:
        return _reject(state, kind, event, REJECT_WRONG_TASK,
                       "task %r is not %r" % (event["task"], protocol["task"]))
    if event["at"] > protocol["as_of"]:
        return _reject(state, kind, event, REJECT_AFTER_AS_OF,
                       "at %s is after the pinned clock %s" % (event["at"], protocol["as_of"]))
    expected = action_key(protocol["task"], kind, event)
    if event["action_key"] != expected:
        return _reject(state, kind, event, REJECT_KEY_MISMATCH,
                       "key %r does not match the content, which gives %r" % (event["action_key"], expected))
    if event["action_key"] in state["keys"]:
        # The same event twice proves nothing twice: the first one already stands, whatever it did.
        return _reject(state, kind, event, REJECT_DUPLICATE_KEY,
                       "action key %r was already delivered" % event["action_key"])
    state["keys"].add(event["action_key"])

    if kind == "rollback":
        return _apply_rollback(state, event)

    stage = state["stages"][kind]
    above = PREREQUISITE[kind]
    if above is not None and state["stages"][above]["status"] != "proven":
        return _reject(state, kind, event, REJECT_PREREQUISITE,
                       "%s is not proven" % above)
    if kind == "implemented":
        return _apply_implemented(state, event)
    if kind == "merged":
        if event["commit"] != state["commit"]:
            return _reject(state, kind, event, REJECT_STALE,
                           "commit %s is not the one in force (%s)" % (event["commit"], state["commit"]))
        stage["status"] = "proven"
        stage["proof"] = _proof(event, pr=event["pr"], commit=event["commit"])
        return {"outcome": "accepted", "proves": True, "reason": None, "detail": None}
    if kind == "deployed":
        if event["revision"] != state["commit"]:
            return _reject(state, kind, event, REJECT_STALE,
                           "revision %s is not the one in force (%s)" % (event["revision"], state["commit"]))
        if event["environment"] != protocol["required_environment"]:
            return _reject(state, kind, event, REJECT_WRONG_ENV,
                           "environment %s is not %s" % (event["environment"], protocol["required_environment"]))
        stage["status"] = "proven"
        stage["proof"] = _proof(event, environment=event["environment"], revision=event["revision"])
        return {"outcome": "accepted", "proves": True, "reason": None, "detail": None}
    if kind == "scenario_verified":
        return _apply_scenario(state, event, protocol)
    return _apply_outcome(state, event, protocol)


def _apply_rollback(state, event):
    """A rollback clears all five stages and retires the commit, so nothing about it comes back."""
    retired = []
    for revision in (state["commit"], event.get("revision")):
        if isinstance(revision, str) and revision and revision not in state["retired"]:
            state["retired"].append(revision)
            retired.append(revision)
    state["commit"] = None
    _clear(state, STAGES, "rollback", event, scenarios=True)
    state["rollbacks"].append({"seq": event["seq"], "action_key": event["action_key"],
                               "at": event["at"], "id": event["id"], "retired": retired})
    return {"outcome": "accepted", "proves": False, "reason": NOTE_ROLLBACK,
            "detail": "retired %s" % (", ".join(retired) if retired else "nothing: no commit was in force")}


def _apply_implemented(state, event):
    commit = event["commit"]
    stage = state["stages"]["implemented"]
    if commit in state["retired"]:
        return _reject(state, "implemented", event, REJECT_STALE,
                       "commit %s was rolled back and cannot be proved again" % commit)
    if state["commit"] is not None and commit != state["commit"]:
        # A different commit is in force: what was proved about the one before it no longer counts.
        _clear(state, STAGES[1:], "new_commit", event, scenarios=True)
    state["commit"] = commit
    stage["status"] = "proven"
    stage["proof"] = _proof(event, commit=commit, branch=event["branch"])
    return {"outcome": "accepted", "proves": True, "reason": None, "detail": None}


def _apply_scenario(state, event, protocol):
    stage = state["stages"]["scenario_verified"]
    if event["revision"] != state["commit"]:
        return _reject(state, "scenario_verified", event, REJECT_STALE,
                       "revision %s is not the one in force (%s)" % (event["revision"], state["commit"]))
    if event["environment"] != protocol["required_environment"]:
        return _reject(state, "scenario_verified", event, REJECT_WRONG_ENV,
                       "environment %s is not %s" % (event["environment"], protocol["required_environment"]))
    if event["scenario"] not in protocol["required_scenarios"]:
        return _reject(state, "scenario_verified", event, REJECT_UNKNOWN_SCENARIO,
                       "scenario %s is not one this protocol requires" % event["scenario"])
    record = {"seq": event["seq"], "action_key": event["action_key"], "run": event["run"],
              "passed": event["passed"], "environment": event["environment"], "revision": event["revision"]}
    stage["scenarios"][event["scenario"]] = record
    outstanding = [name for name in protocol["required_scenarios"]
                   if not stage["scenarios"].get(name, {}).get("passed")]
    if outstanding:
        failed = [name for name in protocol["required_scenarios"]
                  if name in stage["scenarios"] and not stage["scenarios"][name]["passed"]]
        reason = NOTE_NOT_PASSED if failed else NOTE_PARTIAL
        detail = ("%s did not pass" % ", ".join(failed)) if failed else \
            ("still unverified: %s" % ", ".join(outstanding))
        if stage["status"] == "proven":
            # A later run that fails takes the verification away, and with it the credential that
            # was read on the strength of it: a known failure must not end in a recommendation.
            _clear(state, ("scenario_verified", "outcome_credential"), NOTE_REGRESSION, event)
        return {"outcome": "accepted", "proves": False, "reason": reason, "detail": detail}
    stage["status"] = "proven"
    stage["proof"] = _proof(event, scenarios=sorted(stage["scenarios"]))
    return {"outcome": "accepted", "proves": True, "reason": None, "detail": None}


def _apply_outcome(state, event, protocol):
    stage = state["stages"]["outcome_credential"]
    if event["revision"] != state["commit"]:
        return _reject(state, "outcome_credential", event, REJECT_STALE,
                       "revision %s is not the one in force (%s)" % (event["revision"], state["commit"]))
    if event["environment"] != protocol["required_environment"]:
        return _reject(state, "outcome_credential", event, REJECT_WRONG_ENV,
                       "environment %s is not %s" % (event["environment"], protocol["required_environment"]))
    problem = _credential_problem(event, protocol)
    if problem:
        return _reject(state, "outcome_credential", event, REJECT_BAD_CREDENTIAL, problem)
    credential = event["credential"]
    stage["status"] = "proven"
    stage["proof"] = _proof(event, kind=credential["kind"], value=credential["value"],
                            environment=event["environment"], revision=event["revision"])
    return {"outcome": "accepted", "proves": True, "reason": None, "detail": None}


# --- the decision ---------------------------------------------------------------------------


def _stage_report(state, name):
    stage = state["stages"][name]
    report = {
        "status": stage["status"],
        "proof": stage["proof"],
        "blocked_by": _blocked_by(state, name),
        "rejections": stage["rejections"],
        "reset": stage["reset"],
    }
    if name == "scenario_verified":
        report["scenarios"] = {key: stage["scenarios"][key] for key in sorted(stage["scenarios"])}
    return report


def _audit_entry(event, verdict):
    entry = {
        "seq": event.get("seq") if isinstance(event, dict) else None,
        "action_key": event.get("action_key") if isinstance(event, dict) else None,
        "kind": event.get("kind") if isinstance(event, dict) else None,
        "at": event.get("at") if isinstance(event, dict) else None,
        "outcome": verdict["outcome"],
        "proves": verdict["proves"],
        "reason": verdict["reason"],
        "detail": verdict["detail"],
    }
    entry["event"] = event
    return entry


def replay(events, protocol) -> dict:
    """The whole decision: what each stage is, what is missing, and whether to recommend completion."""
    rejections = stream_rejections(events)
    decision = {
        "schema": DECISION_SCHEMA,
        "implementation": IMPLEMENTATION,
        "protocol_sha256": digest(protocol),
        "task": protocol["task"],
        "as_of": protocol["as_of"],
    }
    if rejections:
        # Refused whole: no stage is read, so no stage can be believed.
        decision.update({
            "stream": {"events": len(events), "accepted": 0, "rejected": 0, "refused": True,
                       "rejections": rejections},
            "stages": {name: {"status": "unknown", "proof": None, "blocked_by": None,
                              "rejections": [], "reset": None,
                              **({"scenarios": {}} if name == "scenario_verified" else {})}
                       for name in STAGES},
            "missing": [],
            "recommend_completion": False,
            "decision": "refused",
            "rollbacks": [],
            "audit": [_audit_entry(event, {"outcome": "not_evaluated", "proves": False,
                                           "reason": None, "detail": None}) for event in events],
            "summary": "事件流被拒绝（%s），不给出任何阶段结论。" % "；".join(
                "%s: %s" % (problem["reason"], problem.get("detail", "")) for problem in rejections),
        })
        return decision

    state = empty_state()
    audit = []
    for event in events:
        verdict = apply_event(state, event, protocol)
        audit.append(_audit_entry(event, verdict))

    stages = {name: _stage_report(state, name) for name in STAGES}
    missing = [name for name in STAGES if state["stages"][name]["status"] != "proven"]
    accepted = sum(1 for entry in audit if entry["outcome"] == "accepted")
    decision.update({
        "stream": {"events": len(events), "accepted": accepted,
                   "rejected": len(audit) - accepted, "refused": False, "rejections": []},
        "stages": stages,
        "missing": missing,
        "recommend_completion": not missing,
        "decision": "recommend_completion" if not missing else "incomplete",
        "rollbacks": state["rollbacks"],
        "audit": audit,
    })
    if missing:
        decision["summary"] = "缺 %d 项证明（%s），不建议完成。" % (len(missing), "、".join(missing))
    else:
        decision["summary"] = "五个阶段的证明齐备（提交 %s），建议完成。" % state["commit"]
    return decision


def render(decision) -> str:
    """The one spelling of a decision that is written to a file or compared with one."""
    return json.dumps(decision, ensure_ascii=False, indent=2) + "\n"
