#!/usr/bin/env python3
"""VER-02 (#158): apply the frozen decision rule to a candidate's blind holdout evaluation.

Outcomes: promote_eligible (a human may decide to enable it), rejected, or cannot_promote
(insufficient evidence / integrity failure). Production enablement is never automatic.
"""
from __future__ import annotations

import verifier


def evaluate_candidate(protocol, evaluation):
    """evaluation is the dict blind.run_candidate returns. Returns a decision record."""
    thresholds = protocol["thresholds"]
    decision_rule = protocol["decision_rule"]["order"]
    reasons = []
    checks = {}

    old = evaluation["old_summary"]
    new = evaluation["new_summary"]
    delta = evaluation["delta"]

    # --- 1. integrity ---
    integrity = []
    if evaluation["candidate_digest"] == evaluation["old_digest"]:
        integrity.append("candidate digest equals the old digest (no change to test)")
    if evaluation.get("disjoint") is False:
        integrity.append("holdout is not disjoint from the training cases")
    if not evaluation.get("sealed_before_unblinding", True):
        integrity.append("judgements were not sealed before unblinding")
    expected_old = evaluation.get("expected_old_version_id")
    if expected_old is not None and evaluation.get("old_version_id") != expected_old:
        integrity.append("old version id %r != expected %r" % (evaluation.get("old_version_id"), expected_old))
    checks["integrity"] = {"ok": not integrity, "problems": integrity}

    # --- 2. evidence ---
    evidence_problems = []
    total = evaluation["cases_total"]
    determinate = new.get("determinate", 0)
    if total < thresholds["min_holdout_cases"]:
        evidence_problems.append(
            "holdout has %d cases; the frozen minimum is %d" % (total, thresholds["min_holdout_cases"])
        )
    if determinate < thresholds["min_determinate_cases"]:
        evidence_problems.append(
            "only %d determinate cases; the frozen minimum is %d" % (determinate, thresholds["min_determinate_cases"])
        )
    if old.get("determinate", total) != determinate or old.get("cases_total") != total:
        evidence_problems.append("old and candidate evaluated different case sets")
    unknown_rows = [r["case_id"] for r in evaluation["rows"]["candidate"] if not r.get("determinate", True)]
    if unknown_rows:
        evidence_problems.append("cases with an unknown expected verdict: " + ", ".join(sorted(unknown_rows)))
    checks["evidence"] = {"ok": not evidence_problems, "problems": evidence_problems,
                          "holdout_cases": total, "determinate_cases": determinate}

    # --- 3. severe missed-verification increase ---
    severe_problems = []
    missed_rate_delta = delta.get("missed_verification_rate")
    missed_critical_delta = delta.get("missed_critical_count")
    if missed_rate_delta is not None and missed_rate_delta >= thresholds["severe_missed_verification_rate_increase"] - 1e-12 \
            and missed_rate_delta > 0:
        severe_problems.append(
            "severe missed-verification increase: rate delta %.4f >= %.4f"
            % (missed_rate_delta, thresholds["severe_missed_verification_rate_increase"])
        )
    if missed_critical_delta is not None and missed_critical_delta > thresholds["severe_critical_missed_count_increase"]:
        severe_problems.append(
            "severe missed-verification increase: critical missed count delta %+d > %d"
            % (missed_critical_delta, thresholds["severe_critical_missed_count_increase"])
        )
    checks["severe_missed_verification"] = {"ok": not severe_problems, "problems": severe_problems}

    # --- 4. thresholds ---
    threshold_problems = []
    missed_rate = verifier.metric_from_summary(new, "missed_verification")
    false_reject_rate = verifier.metric_from_summary(new, "false_reject")
    escalation_delta = delta.get("human_escalation_rate")
    if missed_rate is not None and missed_rate > thresholds["max_missed_verification_rate"] + 1e-12:
        threshold_problems.append(
            "missed-verification rate %.4f > frozen maximum %.4f"
            % (missed_rate, thresholds["max_missed_verification_rate"])
        )
    if missed_rate_delta is not None and missed_rate_delta > thresholds["max_missed_verification_rate_increase"] + 1e-12:
        threshold_problems.append(
            "missed-verification rate increased by %.4f" % missed_rate_delta
        )
    if false_reject_rate is not None and false_reject_rate > thresholds["max_false_reject_rate"] + 1e-12:
        threshold_problems.append(
            "false-reject rate %.4f > frozen maximum %.4f"
            % (false_reject_rate, thresholds["max_false_reject_rate"])
        )
    if delta.get("false_reject_rate") is not None and delta["false_reject_rate"] > thresholds["max_false_reject_rate_increase"] + 1e-12:
        threshold_problems.append("false-reject rate increased by %.4f" % delta["false_reject_rate"])
    if escalation_delta is not None and escalation_delta > thresholds["max_human_escalation_rate_increase"] + 1e-12:
        threshold_problems.append(
            "human escalation rate increased by %.4f > frozen maximum %.4f"
            % (escalation_delta, thresholds["max_human_escalation_rate_increase"])
        )
    denied_delta = delta.get("denied_insufficient_as_fail_rate")
    if denied_delta is not None and denied_delta > thresholds.get("max_denied_insufficient_as_fail_rate_increase", 0.0) + 1e-12:
        threshold_problems.append(
            "denied-insufficient-as-fail rate increased by %.4f > frozen maximum %.4f"
            % (denied_delta, thresholds.get("max_denied_insufficient_as_fail_rate_increase", 0.0))
        )
    if thresholds.get("require_strictly_fewer_errors"):
        old_errors = old["counts"]["errors"]
        new_errors = new["counts"]["errors"]
        if new_errors >= old_errors:
            threshold_problems.append(
                "candidate errors %d are not strictly fewer than the old version's %d" % (new_errors, old_errors)
            )
    checks["thresholds"] = {"ok": not threshold_problems, "problems": threshold_problems}

    # --- 4b. budget: human minutes spent on escalations must stay within the frozen cap ---
    budget = protocol.get("budget", {})
    budget_problems = []
    human_minutes = new.get("human_minutes")
    cap = budget.get("max_human_minutes_per_candidate")
    if human_minutes is None:
        budget_problems.append("human minutes are unknown")
    elif cap is not None and human_minutes > cap + 1e-12:
        budget_problems.append("human minutes %.2f > frozen maximum %.2f" % (human_minutes, cap))
    checks["budget"] = {"ok": not budget_problems, "problems": budget_problems}
    threshold_problems.extend(budget_problems)

    # --- 5. human decision ---
    human_decision_required = bool(thresholds.get("production_enablement_requires_human_decision", True))
    allow_auto_adopt = bool(thresholds.get("allow_auto_adopt", False))

    # --- decision ---
    if integrity:
        outcome = "cannot_promote"
        reasons.extend(integrity)
    elif evidence_problems:
        outcome = "cannot_promote"
        reasons.extend(evidence_problems)
    elif severe_problems:
        outcome = "rejected"
        reasons.extend(severe_problems)
    elif threshold_problems:
        outcome = "rejected"
        reasons.extend(threshold_problems)
    else:
        outcome = "promote_eligible"
        reasons.append("all frozen checks passed")

    return {
        "schema": "harness.ver02.decision/v1",
        "candidate_id": evaluation["candidate_id"],
        "old_version_id": evaluation["old_version_id"],
        "outcome": outcome,
        "promote_eligible": outcome == "promote_eligible",
        "production_enabled": False,
        "auto_adopt_refused": True,
        "human_decision_required": human_decision_required and not allow_auto_adopt,
        "auto_adopt_allowed": allow_auto_adopt,
        "reasons": reasons,
        "checks": checks,
        "thresholds_used": thresholds,
        "metrics": {
            "old": old,
            "new": new,
            "delta": delta,
        },
        "rule_order": decision_rule,
    }


def auto_adopt(protocol, decision):
    """Production enablement never happens automatically: always refused."""
    return {
        "schema": "harness.ver02.auto_adopt/v1",
        "candidate_id": decision.get("candidate_id"),
        "requested": True,
        "allowed": False,
        "refused": True,
        "reason": "production enablement requires a human decision; auto_adopt is refused by the frozen protocol",
        "production_enabled": False,
    }
