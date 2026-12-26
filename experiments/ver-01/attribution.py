"""VER-01 (#157): attribution model for verifier feedback.

Links independent verdicts, user corrections and production feedback to the original acceptance
item, the verifier rule version and the evidence; dedupes repeated feedback by
`(item_id, verifier_version, content_digest)`; classifies each unique feedback as one of:

  * `false_accept`        - the verifier passed something the evidence shows is wrong (误放);
  * `false_reject`        - the verifier rejected something the evidence shows is right (误拒);
  * `missing_evidence`    - no usable evidence, or the verifier had no verdict (缺证);
  * `requirement_change`  - the acceptance item's contract changed after the verdict (需求变更);
  * `unknown`             - cannot be linked or no error is claimed (kept explicit, never dropped).

`missing_evidence` and `requirement_change` are NOT verifier errors: `verifier_error` is false.
Every decision carries its rule id and the facts it was decided on (`basis`).

Standard library only; no wall clock, no network, no real home.
"""
from __future__ import annotations

from collections import OrderedDict

from common import content_digest, normalize_content, read_json, sha256_json

CLASSES = ("false_accept", "false_reject", "missing_evidence", "requirement_change", "unknown")
VERIFIER_ERRORS = ("false_accept", "false_reject")
NON_ERRORS = ("missing_evidence", "requirement_change")
ADJUDICATED = VERIFIER_ERRORS + NON_ERRORS
DECISIVE_VERDICTS = ("pass", "fail")

ERROR_RATE_DEFINITION = (
    "verifier errors (false_accept + false_reject) / adjudicated feedback "
    "(false_accept + false_reject + missing_evidence + requirement_change); "
    "unit = one deduped feedback linked to a verification; class `unknown` is excluded "
    "from numerator and denominator and counted in `unknown_feedback`"
)
FALSE_ACCEPT_RATE_DEFINITION = (
    "false_accept / deduped adjudicated feedback whose original verdict was `pass`; "
    "unknown excluded; unit = one deduped feedback"
)
FALSE_REJECT_RATE_DEFINITION = (
    "false_reject / deduped adjudicated feedback whose original verdict was `fail`; "
    "unknown excluded; unit = one deduped feedback"
)
AGREEMENT_DEFINITION = (
    "verifications whose recorded re-verification verdict equals the original verdict / "
    "verifications with a recorded re-verification; unknown re-verifications (null) are "
    "excluded from numerator and denominator and counted in `unknown_rechecks`"
)
ESCALATION_DEFINITION = (
    "verifications answered `escalated: true` / verifications with a recorded escalation "
    "answer; null escalation answers are excluded and counted in `unknown_escalations`"
)


def _ratio(numerator, denominator):
    """A rate with its numerator and denominator explicit; null when the denominator is zero."""
    if denominator == 0:
        return None
    return round(float(numerator) / float(denominator), 6)


def _rate(numerator, denominator, definition, unknown):
    return {
        "numerator": numerator,
        "denominator": denominator,
        "value": _ratio(numerator, denominator),
        "unit": "deduped feedback",
        "definition": definition,
        "unknown_excluded": unknown,
    }


def _ids(rows, key="feedback_id"):
    return sorted(row[key] for row in rows)


def link_and_dedupe(stream):
    """Dedupe repeated feedback by `(item_id, verifier_version, content_digest)`.

    Returns `(unique, groups)` where `unique` is in stream order (the first copy of each key is the
    canonical one) and every group names its canonical id, its copies and the sources it was seen
    from.
    """
    groups = OrderedDict()
    for row in sorted(stream.get("feedbacks", []), key=lambda r: (r["at"], r["feedback_id"])):
        key = (row["item_id"], row["verifier_version"], content_digest(row["content"]))
        groups.setdefault(key, []).append(row)
    unique, info = [], []
    for index, ((item_id, version, digest), rows) in enumerate(groups.items(), 1):
        canonical = rows[0]
        sources = sorted({row["source"] for row in rows})
        unique.append(canonical)
        info.append({
            "dedupe_key": "%s|%s|%s" % (item_id, version, digest[:12]),
            "item_id": item_id,
            "verifier_version": version,
            "content_digest": digest,
            "canonical_feedback_id": canonical["feedback_id"],
            "duplicate_feedback_ids": [row["feedback_id"] for row in rows[1:]],
            "copies": len(rows),
            "sources": sources,
            "first_at": canonical["at"],
            "normalized_content": normalize_content(canonical["content"]),
        })
    return unique, info


def _usable(feedback):
    usable = [e for e in feedback.get("evidence", []) if e.get("usable")]
    unusable = [e for e in feedback.get("evidence", []) if not e.get("usable")]
    return usable, unusable


def _claim_direction(feedback):
    """What the feedback says about the delivery: `wrong`, `right`, `needs_evidence` or `unknown`."""
    claim = feedback.get("claim", {})
    if feedback.get("source") == "independent_verdict":
        reverted = claim.get("reverdict")
        if reverted == "fail":
            return "wrong"
        if reverted == "pass":
            return "right"
        if reverted == "insufficient":
            return "needs_evidence"
        return "unknown"
    reported = claim.get("reported")
    if reported == "accepted_wrong":
        return "wrong"
    if reported == "rejected_wrong":
        return "right"
    if reported == "needs_evidence":
        return "needs_evidence"
    if reported == "requirement_changed":
        return "requirement_changed"
    return "unknown"


def classify(feedback, items_by_id, verification_by_key, versions):
    """Classify one deduped feedback and keep the rule id and facts it was decided on."""
    item_id = feedback.get("item_id")
    version = feedback.get("verifier_version")
    item = items_by_id.get(item_id)
    verification = verification_by_key.get((item_id, version))
    usable, unusable = _usable(feedback)
    direction = _claim_direction(feedback)
    base = {
        "item_id": item_id,
        "verifier_version": version,
        "source": feedback.get("source"),
        "content_digest": content_digest(feedback.get("content", "")),
        "usable_evidence": [e["evidence_id"] for e in usable],
        "unusable_evidence": [e["evidence_id"] for e in unusable],
        "claimed_direction": direction,
        "verifier_verdict": verification.get("verdict") if verification else None,
        "contract_at_verdict": verification.get("contract_version") if verification else None,
        "contract_now": item.get("contract_version") if item else None,
    }

    def result(classification, rule, explanation):
        verifier_error = classification in VERIFIER_ERRORS
        counts_as_verifier_error = verifier_error
        return {
            "feedback_id": feedback["feedback_id"],
            "item_id": item_id,
            "verifier_version": version,
            "classification": classification,
            "verifier_error": verifier_error,
            "counts_as_verifier_error": counts_as_verifier_error,
            "counts_in_error_rate": classification in ADJUDICATED,
            "basis": dict(base, rule=rule, explanation=explanation),
        }

    if item is None:
        return result("unknown", "R-UNKNOWN-ITEM",
                      "the feedback names an item that is not in the acceptance list")
    if version not in versions:
        return result("unknown", "R-UNKNOWN-VERSION",
                      "the feedback names a verifier version with no registered rule set")
    if verification is None:
        return result("unknown", "R-UNKNOWN-NO-VERIFICATION",
                      "no verification record links this item and verifier version")
    if base["contract_at_verdict"] != base["contract_now"]:
        return result("requirement_change", "R-REQ-CHANGE",
                      "the item's contract changed from %s at verdict time to %s now; "
                      "not a verifier error" % (base["contract_at_verdict"], base["contract_now"]))
    if direction in ("unknown", "requirement_changed"):
        return result("unknown", "R-UNKNOWN-CLAIM",
                      "the feedback does not claim the delivery was right or wrong (%s)" % direction)
    if not usable:
        return result("missing_evidence", "R-MISSING-EVIDENCE-NO-EVIDENCE",
                      "the feedback has no usable evidence (%d unusable, %d total); "
                      "not a verifier error" % (len(unusable), len(feedback.get("evidence", []))))
    if base["verifier_verdict"] not in DECISIVE_VERDICTS:
        return result("missing_evidence", "R-MISSING-EVIDENCE-NO-VERDICT",
                      "the verifier had no decisive verdict (%s); not a verifier error"
                      % base["verifier_verdict"])
    if direction == "needs_evidence":
        return result("missing_evidence", "R-MISSING-EVIDENCE-NO-EVIDENCE",
                      "the feedback asks for evidence rather than claiming right or wrong; "
                      "not a verifier error")
    verdict = base["verifier_verdict"]
    if verdict == "pass" and direction == "wrong":
        return result("false_accept", "R-FALSE-ACCEPT",
                      "the verifier passed the item and usable evidence says the delivery is wrong")
    if verdict == "fail" and direction == "right":
        return result("false_reject", "R-FALSE-REJECT",
                      "the verifier rejected the item and usable evidence says the delivery is right")
    if direction == "wrong" and verdict == "fail":
        return result("unknown", "R-UNKNOWN-AGREES",
                      "the feedback says wrong and the verifier also rejected; no error is claimed")
    if direction == "right" and verdict == "pass":
        return result("unknown", "R-UNKNOWN-AGREES",
                      "the feedback says right and the verifier also passed; no error is claimed")
    return result("unknown", "R-UNKNOWN-MISMATCH",
                  "the feedback direction %s does not fit the original verdict %s" % (direction, verdict))


UNATTRIBUTED_RULES = ("R-UNKNOWN-ITEM", "R-UNKNOWN-VERSION", "R-UNKNOWN-NO-VERIFICATION")
ATTRIBUTED_RULES = (
    "R-FALSE-ACCEPT", "R-FALSE-REJECT",
    "R-MISSING-EVIDENCE-NO-EVIDENCE", "R-MISSING-EVIDENCE-NO-VERDICT",
    "R-REQ-CHANGE", "R-UNKNOWN-CLAIM", "R-UNKNOWN-AGREES", "R-UNKNOWN-MISMATCH",
)


def _version_metrics(version, verifications, decisions, feedback_groups):
    """All per-version numbers, with explicit denominators and unknown items kept."""
    all_for_version = [d for d in decisions if d["verifier_version"] == version]
    version_feedback = [d for d in all_for_version if d["basis"]["rule"] not in UNATTRIBUTED_RULES]
    unattributed = [d for d in all_for_version if d["basis"]["rule"] in UNATTRIBUTED_RULES]
    by_class = {name: [d for d in version_feedback if d["classification"] == name] for name in CLASSES}
    adjudicated = [d for d in version_feedback if d["classification"] in ADJUDICATED]
    errors = [d for d in version_feedback if d["classification"] in VERIFIER_ERRORS]
    unknown_feedback = by_class["unknown"]
    passed_adjudicated = [d for d in adjudicated if d["basis"]["verifier_verdict"] == "pass"]
    failed_adjudicated = [d for d in adjudicated if d["basis"]["verifier_verdict"] == "fail"]

    rechecks = [v for v in verifications if v.get("recheck") is not None]
    agreed = [v for v in rechecks if v["recheck"] == v["verdict"]]
    disagreements = [{"verification_id": v["verification_id"], "item_id": v["item_id"],
                      "verdict": v["verdict"], "recheck": v["recheck"]}
                     for v in rechecks if v["recheck"] != v["verdict"]]
    unknown_rechecks = [v["verification_id"] for v in verifications if v.get("recheck") is None]

    escalated_known = [v for v in verifications if v.get("escalated") is not None]
    escalated = [v for v in escalated_known if v["escalated"] is True]
    unknown_escalations = [v["verification_id"] for v in verifications if v.get("escalated") is None]

    cost = {}
    for field in ("tokens", "usd", "human_minutes"):
        known = [v["cost"][field] for v in verifications
                 if isinstance(v.get("cost"), dict) and v["cost"].get(field) is not None]
        missing = [v["verification_id"] for v in verifications
                   if not isinstance(v.get("cost"), dict) or v["cost"].get(field) is None]
        total = None if not known else (sum(known) if field == "tokens" else round(float(sum(known)), 6))
        mean = None if not known else round(float(sum(known)) / len(known), 6)
        cost[field] = {"sum": total, "mean": mean, "n_known": len(known),
                       "n_unknown": len(missing), "unknown_verification_ids": missing}

    raw = sum(g["copies"] for g in feedback_groups if g["verifier_version"] == version)
    return {
        "verifier_version": version,
        "verifications": len(verifications),
        "verdict_counts": {v: sum(1 for x in verifications if x["verdict"] == v)
                           for v in ("pass", "fail", "insufficient")},
        "feedback": {
            "raw": raw,
            "deduped": len(version_feedback) + len(unattributed),
            "attributed_deduped": len(version_feedback),
            "unattributed_deduped": len(unattributed),
            "counts": {name: len(by_class[name]) for name in CLASSES},
            "ids": {name: _ids(by_class[name]) for name in CLASSES},
            "unattributed_ids": _ids(unattributed),
        },
        "error_rate": dict(_rate(len(errors), len(adjudicated), ERROR_RATE_DEFINITION,
                                 len(unknown_feedback) + len(unattributed)),
                           false_accept=len(by_class["false_accept"]),
                           false_reject=len(by_class["false_reject"]),
                           non_errors=len(by_class["missing_evidence"]) + len(by_class["requirement_change"])),
        "false_accept_rate": _rate(len(by_class["false_accept"]), len(passed_adjudicated),
                                   FALSE_ACCEPT_RATE_DEFINITION, len(unknown_feedback)),
        "false_reject_rate": _rate(len(by_class["false_reject"]), len(failed_adjudicated),
                                   FALSE_REJECT_RATE_DEFINITION, len(unknown_feedback)),
        "reverification_agreement": {
            "agreed": len(agreed),
            "compared": len(rechecks),
            "value": _ratio(len(agreed), len(rechecks)),
            "unknown_rechecks": sorted(unknown_rechecks),
            "unknown_recheck_count": len(unknown_rechecks),
            "disagreements": disagreements,
            "definition": AGREEMENT_DEFINITION,
        },
        "cost": cost,
        "human_escalation_rate": {
            "escalated": len(escalated),
            "answered": len(escalated_known),
            "value": _ratio(len(escalated), len(escalated_known)),
            "unknown_escalations": sorted(unknown_escalations),
            "unknown_escalation_count": len(unknown_escalations),
            "definition": ESCALATION_DEFINITION,
        },
        "unknown": {
            "feedback_ids": _ids(unknown_feedback),
            "feedback_count": len(unknown_feedback),
            "recheck_verification_ids": sorted(unknown_rechecks),
            "escalation_verification_ids": sorted(unknown_escalations),
            "cost_unknown_verification_ids": sorted({vid for field in cost.values()
                                                      for vid in field["unknown_verification_ids"]}),
        },
    }


def attribute(stream):
    """Run the full attribution over one `ver01.stream/v1` document and return the report."""
    items_by_id = {item["item_id"]: item for item in stream.get("items", [])}
    verification_by_key = {(v["item_id"], v["verifier_version"]): v for v in stream.get("verifications", [])}
    versions = list(stream.get("versions", []))
    unique, groups = link_and_dedupe(stream)
    decisions = [classify(f, items_by_id, verification_by_key, versions) for f in unique]
    verifications = stream.get("verifications", [])

    version_reports = OrderedDict()
    for version in versions:
        version_reports[version] = _version_metrics(
            version,
            [v for v in verifications if v["verifier_version"] == version],
            decisions,
            [g for g in groups if g["verifier_version"] == version],
        )

    unattributed = [d for d in decisions if d["basis"]["rule"] in UNATTRIBUTED_RULES]
    all_counts = {name: sum(1 for d in decisions if d["classification"] == name) for name in CLASSES}
    adjudicated = [d for d in decisions if d["classification"] in ADJUDICATED]
    errors = [d for d in decisions if d["classification"] in VERIFIER_ERRORS]
    raw_feedback = len(stream.get("feedbacks", []))
    report = {
        "schema": "ver01.report/v1",
        "stream": {
            "schema": stream.get("schema"),
            "seed": stream.get("seed"),
            "sha256": sha256_json(stream),
        },
        "overall": {
            "verifications": len(verifications),
            "feedback_raw": raw_feedback,
            "feedback_deduped": len(unique),
            "duplicates_removed": raw_feedback - len(unique),
            "class_counts": all_counts,
            "error_rate": _rate(len(errors), len(adjudicated), ERROR_RATE_DEFINITION,
                                all_counts["unknown"]),
            "verifier_errors": len(errors),
            "non_errors": all_counts["missing_evidence"] + all_counts["requirement_change"],
            "unknown_feedback": all_counts["unknown"],
            "unattributed": len(unattributed),
        },
        "versions": version_reports,
        "unattributed": unattributed,
        "decisions": decisions,
        "dedupe": groups,
        "basis": {
            "rules_file": "experiments/ver-01/rules.json",
            "rules_version": "ver01-attribution-v1",
            "decision_basis_fields": [
                "rule", "explanation", "item_id", "verifier_version", "source", "content_digest",
                "claimed_direction", "verifier_verdict", "contract_at_verdict", "contract_now",
                "usable_evidence", "unusable_evidence",
            ],
        },
    }
    return report


def assert_attribution_report(report):
    """Invariants that must hold for every report; returns a list of problems (empty when sound)."""
    problems = []
    if report.get("schema") != "ver01.report/v1":
        problems.append("unexpected report schema")
    overall = report.get("overall", {})
    counts = overall.get("class_counts", {})
    if sum(counts.get(name, 0) for name in CLASSES) != overall.get("feedback_deduped"):
        problems.append("class counts do not sum to the deduped feedback count")
    if overall.get("feedback_raw", 0) - overall.get("feedback_deduped", 0) != overall.get("duplicates_removed"):
        problems.append("duplicates removed does not equal raw minus deduped")
    if overall.get("verifier_errors") != counts.get("false_accept", 0) + counts.get("false_reject", 0):
        problems.append("verifier errors are not false_accept + false_reject")
    if overall.get("non_errors") != counts.get("missing_evidence", 0) + counts.get("requirement_change", 0):
        problems.append("non-errors are not missing_evidence + requirement_change")
    if overall.get("unattributed") != sum(
            1 for d in report.get("decisions", []) if d["basis"]["rule"] in UNATTRIBUTED_RULES):
        problems.append("unattributed does not equal the decisions with an unattributed rule")
    linked_unknown = sum(1 for d in report.get("decisions", [])
                         if d["classification"] == "unknown" and d["basis"]["rule"] not in UNATTRIBUTED_RULES)
    if overall.get("unknown_feedback") != linked_unknown + overall.get("unattributed", -1):
        problems.append("unknown feedback is not linked unknown + unattributed")
    for version, metrics in report.get("versions", {}).items():
        rate = metrics.get("error_rate", {})
        c = metrics.get("feedback", {}).get("counts", {})
        if rate.get("numerator") != c.get("false_accept", 0) + c.get("false_reject", 0):
            problems.append("%s: error_rate numerator is not false_accept + false_reject" % version)
        if rate.get("denominator") != sum(c.get(name, 0) for name in ADJUDICATED):
            problems.append("%s: error_rate denominator is not the four adjudicated classes" % version)
        for field in ("false_accept", "false_reject", "missing_evidence", "requirement_change", "unknown"):
            if field not in c:
                problems.append("%s: missing class %s" % (version, field))
        if metrics.get("reverification_agreement", {}).get("compared", 0) == 0:
            if metrics.get("reverification_agreement", {}).get("value") is not None:
                problems.append("%s: zero compared rechecks must give null, not a value" % version)
    for decision in report.get("decisions", []):
        if decision["verifier_error"] != (decision["classification"] in VERIFIER_ERRORS):
            problems.append("%s: verifier_error disagrees with class" % decision["feedback_id"])
        if decision["classification"] in NON_ERRORS and decision["verifier_error"]:
            problems.append("%s: non-error class counted as verifier error" % decision["feedback_id"])
        if not decision.get("basis", {}).get("rule"):
            problems.append("%s: no rule in the decision basis" % decision["feedback_id"])
    return problems


def load(path):
    return read_json(path)
