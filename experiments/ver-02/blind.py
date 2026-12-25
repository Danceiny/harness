#!/usr/bin/env python3
"""VER-02 (#158) blind holdout evaluation: compare the old and a candidate rule version on the
verifier-side holdout, case by case, with the arm labels blinded until every judgement is sealed.

Blinding: per case, arm A and arm B are the two versions in an order chosen by the first bit of
sha256(protocol_sha256 + ":" + case_id). The judge receives the expected answer and the two
unlabeled verdicts (A, B) and returns its judgement before the unblinding map is applied.
"""
from __future__ import annotations

import json
from pathlib import Path

import verifier


def arm_labels(protocol_sha, case_id):
    """Deterministic blind order: returns ("A", "B") meaning A is old and B is candidate, or
    ("B", "A") for the flipped order. Pure function of the frozen protocol digest and case id."""
    bit = int(verifier.sha256_text(protocol_sha + ":" + case_id)[0], 16) % 2
    return ("A", "B") if bit == 0 else ("B", "A")


def judge(case, expected, critical, verdict_a, verdict_b):
    """Blind judge: picks the better of the two unlabeled verdicts for this case and classifies
    both. The judge does not see which version produced A or B. Returns a sealed judgement:
    the winner label (or "tie"), and the loss class of each label. A sealed judgement is a pure
    function of the inputs and is checked by replaying it after unblinding."""
    outcome_a = verifier.classify(expected, critical, verdict_a)
    outcome_b = verifier.classify(expected, critical, verdict_b)
    weight_a, weight_b = outcome_a["weight"], outcome_b["weight"]
    if weight_a < weight_b:
        winner = "A"
    elif weight_b < weight_a:
        winner = "B"
    else:
        winner = "tie"
    return {
        "case_id": case["case_id"],
        "winner": winner,
        "a": {"verdict": verdict_a, "loss": outcome_a["loss"], "weight": weight_a},
        "b": {"verdict": verdict_b, "loss": outcome_b["loss"], "weight": weight_b},
    }


def seal_judgements(labelled_cases):
    """labelled_cases: [{"case_id","expected","critical","old","candidate","order"}] where order is
    the (old_label, candidate_label) pair. Returns sealed list with the unblinding map kept apart."""
    sealed = []
    unblinding = {}
    for row in labelled_cases:
        old_label, candidate_label = row["order"]
        labels = {old_label: row["old"], candidate_label: row["candidate"]}
        judgement = judge(
            {"case_id": row["case_id"]}, row["expected"], row["critical"],
            labels["A"], labels["B"],
        )
        sealed.append(judgement)
        unblinding[row["case_id"]] = {"A": "old" if old_label == "A" else "candidate",
                                      "B": "old" if old_label == "B" else "candidate"}
    return sealed, unblinding


def unblind(sealed, unblinding):
    """Apply the unblinding map to sealed judgements and return per-version rows."""
    old_rows, new_rows = [], []
    for judgement in sealed:
        mapping = unblinding[judgement["case_id"]]
        for label in ("A", "B"):
            side = mapping[label]
            key = label.lower()
            row = {
                "case_id": judgement["case_id"],
                "verdict": judgement[key]["verdict"],
                "loss": judgement[key]["loss"],
                "weight": judgement[key]["weight"],
            }
            if side == "old":
                old_rows.append(row)
            else:
                new_rows.append(row)
    return old_rows, new_rows


def run_candidate(protocol, old_version, candidate_version, holdout_cases, answer_key,
                  human_minutes_per_escalation):
    """Evaluate one candidate on the holdout, sealing every judgement before unblinding."""
    protocol_sha = verifier.protocol_sha256()
    labelled = []
    old_digest = verifier.version_digest(old_version)
    candidate_digest = verifier.version_digest(candidate_version)
    for case in holdout_cases:
        answer = answer_key.get(case["case_id"], {})
        expected = answer.get("expected")
        critical = bool(answer.get("critical", False))
        old_result = verifier.evaluate(old_version, case)
        new_result = verifier.evaluate(candidate_version, case)
        order = arm_labels(protocol_sha, case["case_id"])
        labelled.append({
            "case_id": case["case_id"],
            "expected": expected,
            "critical": critical,
            "order": order,
            "old": old_result["verdict"],
            "candidate": new_result["verdict"],
            "old_rule": old_result["rule"],
            "candidate_rule": new_result["rule"],
        })
    sealed, unblinding = seal_judgements(labelled)
    old_rows, new_rows = unblind(sealed, unblinding)
    # attach expected/critical/loss flags back per case so the summary can classify
    by_id = {row["case_id"]: row for row in labelled}
    enriched = {}
    for side, rows in (("old", old_rows), ("candidate", new_rows)):
        out = []
        for row in rows:
            meta = by_id[row["case_id"]]
            outcome = verifier.classify(meta["expected"], meta["critical"], row["verdict"])
            out.append({
                "case_id": row["case_id"],
                "expected": meta["expected"],
                "critical": meta["critical"],
                "verdict": row["verdict"],
                "loss": outcome["loss"],
                "weight": outcome["weight"],
                "missed_verification": outcome["missed_verification"],
                "missed_critical": outcome["missed_critical"],
                "false_reject": outcome["false_reject"],
                "escalated": outcome["escalated"],
                "error": outcome["error"],
                "determinate": outcome["determinate"],
                "rule": meta["old_rule"] if side == "old" else meta["candidate_rule"],
            })
        enriched[side] = out
    old_summary = verifier.summarize(enriched["old"], human_minutes_per_escalation)
    new_summary = verifier.summarize(enriched["candidate"], human_minutes_per_escalation)
    delta = verifier.delta_between(old_summary, new_summary, human_minutes_per_escalation)
    return {
        "candidate_id": candidate_version["id"],
        "old_version_id": old_version["id"],
        "old_digest": old_digest,
        "candidate_digest": candidate_digest,
        "protocol_sha256": protocol_sha,
        "cases_total": len(holdout_cases),
        "sealed_judgements": sealed,
        "unblinding": unblinding,
        "old_summary": old_summary,
        "new_summary": new_summary,
        "delta": delta,
        "rows": {"old": enriched["old"], "candidate": enriched["candidate"]},
        "labelled": [
            {k: row[k] for k in ("case_id", "expected", "critical", "order", "old", "candidate")}
            for row in labelled
        ],
    }
