#!/usr/bin/env python3
"""VER-02 (#158): version lifecycle for verifier rule versions: apply a candidate on a human
decision, monitor for rollback triggers, roll back to the previous version id and digest.

Production enablement is never automatic. A simulated human decision in the rollback drill is
labelled not-production; the state records the decision verbatim.
"""
from __future__ import annotations

import copy

import verifier

STATE_SCHEMA = "harness.ver02.active/v1"


def _entry(version):
    return {
        "id": version["id"],
        "digest": verifier.version_digest(version),
        "version": copy.deepcopy(version),
    }


def initial_state(old_version):
    return {
        "schema": STATE_SCHEMA,
        "active": _entry(old_version),
        "previous": None,
        "history": [{"event": "initial", "id": old_version["id"],
                     "digest": verifier.version_digest(old_version)}],
    }


def state_digest(state):
    """Digest of the active version's rule document (the value rollback must restore)."""
    return state["active"]["digest"]


def check_state(state):
    """Problems: the active entry's recorded digest does not match its rule document."""
    problems = []
    active = state.get("active")
    if not active:
        return ["no active version"]
    problems.extend(verifier.check_rule_version(active.get("version") or {}))
    if active.get("id") != (active.get("version") or {}).get("id"):
        problems.append("active id does not match its rule document id")
    computed = verifier.version_digest(active.get("version") or {})
    if computed != active.get("digest"):
        problems.append("active digest %s does not match its rule document %s" % (active.get("digest"), computed))
    return problems


def check_human_decision(decision, protocol_sha, expected_protocol_sha):
    """Validate a human decision record. Returns (ok, problems)."""
    problems = []
    if not isinstance(decision, dict):
        return False, ["human decision is missing"]
    if decision.get("kind") == "auto_adopt" or decision.get("auto") is True:
        problems.append("auto_adopt is refused: production enablement requires a human decision")
    if decision.get("decision") != "approve":
        problems.append("human decision is not approve: %r" % decision.get("decision"))
    if not isinstance(decision.get("decided_by"), str) or not decision.get("decided_by").strip():
        problems.append("human decision has no decider")
    if decision.get("protocol_sha256") != expected_protocol_sha:
        problems.append(
            "protocol sha256 in the decision (%r) differs from the frozen one (%s)"
            % (decision.get("protocol_sha256"), expected_protocol_sha)
        )
    return not problems, problems


def apply_candidate(state, candidate_version, human_decision, expected_protocol_sha,
                    protocol_sha=None, production=False):
    """Apply a candidate on a recorded human decision.

    `production=True` requires a non-simulated decision; the rollback drill passes a simulated
    decision and production=False, and the resulting state says `production_enabled: False`.
    """
    protocol_sha = protocol_sha or verifier.protocol_sha256()
    ok, problems = check_human_decision(human_decision, protocol_sha, expected_protocol_sha)
    if production and isinstance(human_decision, dict) and human_decision.get("simulated") is True:
        ok = False
        problems.append("a simulated human decision cannot enable a version in production")
    candidate_problems = verifier.check_rule_version(candidate_version)
    if candidate_problems:
        ok = False
        problems.extend(candidate_problems)
    result = {
        "schema": "harness.ver02.lifecycle/v1",
        "action": "apply",
        "applied": ok,
        "production_enabled": bool(ok and production),
        "problems": problems,
        "human_decision": human_decision,
    }
    if not ok:
        result["state"] = copy.deepcopy(state)
        return result
    new_state = copy.deepcopy(state)
    entry = _entry(candidate_version)
    new_state["previous"] = new_state["active"]
    new_state["active"] = entry
    new_state["history"].append({
        "event": "apply",
        "id": entry["id"],
        "digest": entry["digest"],
        "decided_by": human_decision.get("decided_by"),
        "simulated": bool(human_decision.get("simulated")),
        "production": bool(production),
    })
    result["state"] = new_state
    result["added_digest"] = entry["digest"]
    result["previous_id"] = new_state["previous"]["id"]
    return result


def rollback_triggers(protocol, protocol_sha, old_summary, new_summary, delta, expected_protocol_sha=None):
    """Which frozen rollback triggers fire for an observed post-enablement comparison."""
    thresholds = protocol["thresholds"]
    fired = []
    if expected_protocol_sha is not None and protocol_sha != expected_protocol_sha:
        fired.append("protocol_sha256_mismatch")
    missed_rate_delta = delta.get("missed_verification_rate")
    if missed_rate_delta is not None and missed_rate_delta > 0 and \
            missed_rate_delta >= thresholds["severe_missed_verification_rate_increase"] - 1e-12:
        fired.append("severe_missed_verification_increase")
    if delta.get("missed_critical_count") is not None and \
            delta["missed_critical_count"] > thresholds["severe_critical_missed_count_increase"]:
        fired.append("severe_missed_verification_increase")
    missed_rate = verifier.metric_from_summary(new_summary, "missed_verification")
    if missed_rate is not None and missed_rate > thresholds["max_missed_verification_rate"] + 1e-12:
        fired.append("missed_verification_rate_above_max")
    false_reject_rate = verifier.metric_from_summary(new_summary, "false_reject")
    if false_reject_rate is not None and false_reject_rate > thresholds["max_false_reject_rate"] + 1e-12:
        fired.append("false_reject_rate_above_max")
    escalation_delta = delta.get("human_escalation_rate")
    if escalation_delta is not None and escalation_delta > thresholds["max_human_escalation_rate_increase"] + 1e-12:
        fired.append("human_escalation_rate_increase_above_max")
    # preserve frozen order, unique
    ordered = [code for code in protocol["rollback"].get("trigger_kinds", fired) if code in fired]
    return ordered


def rollback(state, trigger_codes, protocol, protocol_sha, expected_protocol_sha):
    """Roll back the active version to the previous one. Returns a result record; the state is
    unchanged when there is no previous version or the protocol digest does not match."""
    result = {
        "schema": "harness.ver02.lifecycle/v1",
        "action": "rollback",
        "rolled_back": False,
        "problems": [],
        "trigger_codes": list(trigger_codes),
    }
    known = set(protocol["rollback"].get("trigger_kinds", []))
    unknown = [code for code in trigger_codes if known and code not in known]
    if unknown:
        result["problems"].append("unknown rollback trigger(s): " + ", ".join(unknown))
    if protocol_sha != expected_protocol_sha:
        result["problems"].append(
            "protocol sha256 mismatch: %s != frozen %s" % (protocol_sha, expected_protocol_sha)
        )
        if "protocol_sha256_mismatch" not in result["trigger_codes"]:
            result["trigger_codes"].append("protocol_sha256_mismatch")
    if state.get("previous") is None:
        result["problems"].append("no previous version to roll back to")
    if not trigger_codes and not result["problems"]:
        result["problems"].append("no rollback trigger fired")
    if result["problems"]:
        result["state"] = copy.deepcopy(state)
        return result
    new_state = copy.deepcopy(state)
    target = new_state["previous"]
    before = new_state["active"]
    new_state["active"] = target
    new_state["previous"] = None
    new_state["history"].append({
        "event": "rollback",
        "from": before["id"],
        "from_digest": before["digest"],
        "to": target["id"],
        "to_digest": target["digest"],
        "trigger_codes": list(trigger_codes),
    })
    result["rolled_back"] = True
    result["restored_id"] = target["id"]
    result["restored_digest"] = target["digest"]
    result["rolled_back_from"] = before["id"]
    result["state"] = new_state
    return result
