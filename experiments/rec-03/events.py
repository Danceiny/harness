#!/usr/bin/env python3
"""REC-03 (#421): the synthetic event streams the replay is judged on.

Every value here is made up and carries a `SYNTH-` prefix (or the `rec03/` branch prefix), so that
nothing in this directory can be mistaken for a real commit, pull request, order or receipt. The
streams are built by a function of their name: no clock, no randomness, no file.

Run: python3 -B experiments/rec-03/replay.py --list
"""
from __future__ import annotations

import stages

TASK = "T-rec03-demo"
C1 = "SYNTH-COMMIT-0001"
C2 = "SYNTH-COMMIT-0002"
PR1 = "SYNTH-PR-9001"
PR2 = "SYNTH-PR-9002"
BRANCH = "rec03/demo"
BRANCH_RETRY = "rec03/demo-retry"
ROLLBACK_ID = "SYNTH-RB-9001"
ORDER = "SYNTH-ORD-0001"
ORDER_2 = "SYNTH-ORD-0002"

FIRST = {
    "implemented": "2026-01-05T09:00:00Z",
    "merged": "2026-01-05T09:10:00Z",
    "deployed": "2026-01-05T09:20:00Z",
    "quote-200": "2026-01-05T09:30:00Z",
    "refund-cancel": "2026-01-05T09:40:00Z",
    "outcome": "2026-01-05T09:50:00Z",
    "rollback": "2026-01-05T10:00:00Z",
}
#: The second generation, after a rollback: every stamp later than the first, still before as_of.
SECOND = {
    "implemented": "2026-01-05T10:10:00Z",
    "merged": "2026-01-05T10:20:00Z",
    "deployed": "2026-01-05T10:30:00Z",
    "quote-200": "2026-01-05T10:40:00Z",
    "refund-cancel": "2026-01-05T10:50:00Z",
    "outcome": "2026-01-05T11:00:00Z",
}


def _event(kind, at, **fields):
    event = {"kind": kind, "task": TASK, "at": at}
    event.update(fields)
    event["action_key"] = stages.action_key(TASK, kind, event)
    return event


def implemented(at, commit=C1, branch=BRANCH):
    return _event("implemented", at, commit=commit, branch=branch)


def merged(at, pr=PR1, commit=C1):
    return _event("merged", at, pr=pr, commit=commit)


def deployed(at, environment="prod", revision=C1):
    return _event("deployed", at, environment=environment, revision=revision)


def scenario(at, name, passed=True, revision=C1, environment="prod", run=1):
    return _event("scenario_verified", at, scenario=name, revision=revision,
                  environment=environment, passed=passed, run=run)


def outcome(at, value=ORDER, kind="order_no", revision=C1, environment="prod"):
    return _event("outcome_credential", at, credential={"kind": kind, "value": value},
                  revision=revision, environment=environment)


def rollback(at, identifier=ROLLBACK_ID, revision=C1):
    return _event("rollback", at, id=identifier, revision=revision)


def numbered(events):
    """One stream, one counter, from 1: what a host that delivers in order writes."""
    return [dict(event, seq=index) for index, event in enumerate(events, start=1)]


def five(stamps=FIRST, commit=C1, pr=PR1, branch=BRANCH, environment="prod",
         scenarios=("quote-200", "refund-cancel"), passed=True, value=ORDER):
    """The five proofs of one delivery, in the order a delivery reaches them."""
    events = [implemented(stamps["implemented"], commit=commit, branch=branch),
              merged(stamps["merged"], pr=pr, commit=commit),
              deployed(stamps["deployed"], environment=environment, revision=commit)]
    for name in scenarios:
        events.append(scenario(stamps[name], name, passed=passed, revision=commit, environment=environment))
    events.append(outcome(stamps["outcome"], value=value, revision=commit, environment=environment))
    return events


def without(events, kind):
    return [event for event in events if event["kind"] != kind]


def _complete():
    return numbered(five())


def _missing_implementation():
    return numbered(without(five(), "implemented"))


def _missing_merge():
    return numbered(without(five(), "merged"))


def _missing_deploy():
    return numbered(without(five(), "deployed"))


def _missing_scenario():
    return numbered([event for event in five() if event["kind"] != "scenario_verified"])


def _missing_outcome():
    return numbered(without(five(), "outcome_credential"))


def _rollback_then_nothing():
    return numbered(five() + [rollback(FIRST["rollback"])])


def _rollback_then_reprove():
    return numbered(five() + [rollback(FIRST["rollback"])]
                    + five(SECOND, commit=C2, pr=PR2, branch=BRANCH_RETRY, value=ORDER_2))


def _rollback_stale_reproof():
    """After the rollback the host tries to prove the rolled-back commit again, with new events."""
    return numbered(five() + [
        rollback(FIRST["rollback"]),
        implemented(SECOND["implemented"], commit=C1, branch=BRANCH_RETRY),
        merged(SECOND["merged"], pr=PR2, commit=C1),
        scenario(SECOND["quote-200"], "quote-200", revision=C1, run=2),
        outcome(SECOND["refund-cancel"], value=ORDER_2, revision=C1),
    ])


def _new_commit_supersedes():
    return numbered(five() + [implemented(SECOND["implemented"], commit=C2, branch=BRANCH_RETRY)])


def _deploy_wrong_env():
    return numbered(five(environment="staging"))


def _scenario_failed():
    """The second required scenario was run and did not pass: that is an observation, not a proof."""
    return numbered([
        implemented(FIRST["implemented"]),
        merged(FIRST["merged"]),
        deployed(FIRST["deployed"]),
        scenario(FIRST["quote-200"], "quote-200"),
        scenario(FIRST["refund-cancel"], "refund-cancel", passed=False),
        outcome(FIRST["outcome"]),
    ])


def _partial_scenarios():
    return numbered(five(scenarios=("quote-200",)))


def _scenario_regression():
    """Everything passed and the credential was read; then a second run of one scenario fails."""
    return numbered(five() + [scenario(SECOND["quote-200"], "refund-cancel", passed=False, run=2)])


def _redelivered_duplicate():
    """At-least-once delivery: the last event arrives twice. The decision must not move."""
    events = five()
    return numbered(events + [dict(events[-1])])


def _key_mismatch():
    events = five()
    events[-1] = dict(events[-1], action_key="rec03:%s:outcome_credential:order_no:%s" % (TASK, "SYNTH-ORD-9999"))
    return numbered(events)


def _credential_not_synthetic():
    return numbered(five(value="SAMPLE-NOT-SYNTH-0001"))


def _event_after_clock():
    events = five()
    events[-1] = outcome("2026-01-05T13:00:00Z")
    return numbered(events)


def _seq_gap():
    """The deploy never arrived and the host did not renumber: seq 3 is a hole."""
    return [event for event in _complete() if event["kind"] != "deployed"]


def _seq_reversed():
    events = _complete()
    events[2], events[3] = events[3], events[2]
    return events


def _duplicate_seq():
    events = _complete()
    return events[:3] + [dict(events[2])] + events[3:]


STREAMS = {
    "complete": _complete,
    "missing_implementation": _missing_implementation,
    "missing_merge": _missing_merge,
    "missing_deploy": _missing_deploy,
    "missing_scenario": _missing_scenario,
    "missing_outcome": _missing_outcome,
    "rollback_then_nothing": _rollback_then_nothing,
    "rollback_then_reprove": _rollback_then_reprove,
    "rollback_stale_reproof": _rollback_stale_reproof,
    "new_commit_supersedes": _new_commit_supersedes,
    "deploy_wrong_env": _deploy_wrong_env,
    "scenario_failed": _scenario_failed,
    "partial_scenarios": _partial_scenarios,
    "scenario_regression": _scenario_regression,
    "redelivered_duplicate": _redelivered_duplicate,
    "key_mismatch": _key_mismatch,
    "credential_not_synthetic": _credential_not_synthetic,
    "event_after_clock": _event_after_clock,
    "seq_gap": _seq_gap,
    "seq_reversed": _seq_reversed,
    "duplicate_seq": _duplicate_seq,
}

#: What each stream is there to show, and the decision it must reach. Written before the first run.
EXPECTED = {
    "complete": "recommend_completion",
    "missing_implementation": "incomplete",
    "missing_merge": "incomplete",
    "missing_deploy": "incomplete",
    "missing_scenario": "incomplete",
    "missing_outcome": "incomplete",
    "rollback_then_nothing": "incomplete",
    "rollback_then_reprove": "recommend_completion",
    "rollback_stale_reproof": "incomplete",
    "new_commit_supersedes": "incomplete",
    "deploy_wrong_env": "incomplete",
    "scenario_failed": "incomplete",
    "partial_scenarios": "incomplete",
    "scenario_regression": "incomplete",
    "redelivered_duplicate": "recommend_completion",
    "key_mismatch": "incomplete",
    "credential_not_synthetic": "incomplete",
    "event_after_clock": "incomplete",
    "seq_gap": "refused",
    "seq_reversed": "refused",
    "duplicate_seq": "refused",
}


def stream(name):
    return STREAMS[name]()


def names():
    return list(STREAMS)
