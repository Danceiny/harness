"""VER-01 (#157): reproduction cases, one per feedback kind.

A reproduction case is a minimal, self-contained stream (one item, one verification, one unique
feedback with its duplicates) that produces the recorded classification when run back through
`attribution.attribute`. Each case keeps the expected class, whether it counts as a verifier error,
the rule id and the decision basis, and the actual observed output.

`reproduce(stream, report)` returns a list of `ver01.repro/v1` cases in the fixed order
false_accept, false_reject, missing_evidence, requirement_change (plus `unknown` when present).
"""
from __future__ import annotations

from common import content_digest, sha256_json
from attribution import ADJUDICATED, ATTRIBUTED_RULES, VERIFIER_ERRORS, attribute

REQUIRED_KINDS = ("false_accept", "false_reject", "missing_evidence", "requirement_change")


def _case_for(report, stream, classification, order):
    decision = next((d for d in report["decisions"] if d["classification"] == classification
                     and d["basis"]["rule"] in ATTRIBUTED_RULES), None)
    if decision is None:
        return None
    item_id, version = decision["item_id"], decision["verifier_version"]
    item = next(i for i in stream["items"] if i["item_id"] == item_id)
    verification = next(v for v in stream["verifications"]
                        if v["item_id"] == item_id and v["verifier_version"] == version)
    digest = decision["basis"]["content_digest"]
    copies = [f for f in stream["feedbacks"]
              if (f["item_id"], f["verifier_version"]) == (item_id, version)
              and content_digest(f["content"]) == digest]
    canonical_id = decision["feedback_id"]
    mini = {
        "schema": "ver01.stream/v1",
        "seed": stream.get("seed"),
        "versions": [version],
        "items": [item],
        "verifications": [verification],
        "feedbacks": copies,
    }
    mini_report = attribute(mini)
    observed_decision = next(d for d in mini_report["decisions"] if d["feedback_id"] == canonical_id)
    reproduced = (
        observed_decision["classification"] == classification
        and observed_decision["verifier_error"] == (classification in VERIFIER_ERRORS)
        and observed_decision["basis"]["rule"] == decision["basis"]["rule"]
        and len(mini_report["decisions"]) == 1
    )
    return {
        "schema": "ver01.repro/v1",
        "order": order,
        "case_id": "repro-%s" % classification,
        "kind": classification,
        "expected_classification": classification,
        "expected_verifier_error": classification in VERIFIER_ERRORS,
        "expected_counts_as_verifier_error": classification in VERIFIER_ERRORS,
        "expected_rule": decision["basis"]["rule"],
        "feedback_id": canonical_id,
        "item_id": item_id,
        "verifier_version": version,
        "evidence": decision["basis"]["usable_evidence"],
        "basis": decision["basis"],
        "input": mini,
        "input_sha256": sha256_json(mini),
        "observed": {
            "classification": observed_decision["classification"],
            "verifier_error": observed_decision["verifier_error"],
            "rule": observed_decision["basis"]["rule"],
            "deduped_feedback": mini_report["overall"]["feedback_deduped"],
            "raw_feedback": mini_report["overall"]["feedback_raw"],
        },
        "reproduced": reproduced,
    }


def reproduce(stream, report):
    """One reproduction case per kind; cases that did not reproduce say so in `reproduced`."""
    cases = []
    order = 0
    for classification in REQUIRED_KINDS + ("unknown",):
        case = _case_for(report, stream, classification, order)
        if case is not None:
            order += 1
            cases.append(case)
    return cases


def repro_problems(cases, require_all=True):
    """What is wrong with a list of reproduction cases (empty when sound)."""
    problems = []
    seen = {case["kind"] for case in cases if case.get("reproduced")}
    if require_all:
        for kind in REQUIRED_KINDS:
            if kind not in seen:
                problems.append("no reproduced case for %s" % kind)
    for case in cases:
        kind = case["kind"]
        if not case.get("reproduced"):
            problems.append("%s did not reproduce (%s -> %s)" % (
                case["case_id"], kind, case.get("observed")))
        expect_error = kind in VERIFIER_ERRORS
        if case["expected_verifier_error"] != expect_error:
            problems.append("%s: expected_verifier_error is wrong" % case["case_id"])
        if kind not in ADJUDICATED and case["expected_counts_as_verifier_error"]:
            problems.append("%s: a non-adjudicated class is counted as a verifier error" % case["case_id"])
        if not case.get("input", {}).get("feedbacks"):
            problems.append("%s: no feedback in the reproduction input" % case["case_id"])
    return problems
