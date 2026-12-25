#!/usr/bin/env python3
"""VER-02 (#158) driver: freeze check, derivation, blind holdout evaluation, promotion decisions,
auto-adopt refusal and the rollback drill. Writes every result to results/.

Offline, standard library Python only. Never reads or writes the real ~/.harness.
"""
from __future__ import annotations

import copy
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import blind  # noqa: E402
import decision as decisions  # noqa: E402
import derive  # noqa: E402
import lifecycle  # noqa: E402
import verifier  # noqa: E402

SCHEMA_SUMMARY = "harness.ver02.summary/v1"


def check_budget(protocol, candidate_ids, holdout_count):
    """Refuse before running when the frozen budget would be exceeded."""
    budget = protocol["budget"]
    problems = []
    if len(candidate_ids) > budget["max_candidates"]:
        problems.append("candidates %d > max_candidates %d" % (len(candidate_ids), budget["max_candidates"]))
    if holdout_count > budget["max_holdout_cases_per_candidate"]:
        problems.append("holdout cases %d > max_holdout_cases_per_candidate %d"
                        % (holdout_count, budget["max_holdout_cases_per_candidate"]))
    pairs = len(candidate_ids) * holdout_count
    if pairs > budget["max_pairs_total"]:
        problems.append("pairs %d > max_pairs_total %d" % (pairs, budget["max_pairs_total"]))
    invocations = 2 * pairs
    if invocations > budget["max_verifier_invocations"]:
        problems.append("verifier invocations %d > max_verifier_invocations %d"
                        % (invocations, budget["max_verifier_invocations"]))
    return {"ok": not problems, "problems": problems, "pairs": pairs,
            "verifier_invocations": invocations, "candidates": len(candidate_ids),
            "holdout_cases": holdout_count}


def load_inputs(root):
    protocol = verifier.load_protocol(root / "protocol.json")
    frozen_problems = verifier.verify_frozen_inputs(protocol, root)
    if frozen_problems:
        raise SystemExit("frozen input mismatch: " + "; ".join(frozen_problems))
    paths = protocol["inputs"]
    old = verifier.load_json(root / paths["old_version"]["path"])
    training_cases = verifier.load_json(root / paths["training_cases"]["path"])
    training_answers = verifier.load_json(root / paths["training_answers"]["path"])
    attribution = verifier.load_json(root / paths["attribution"]["path"])
    holdout_cases = verifier.load_json(root / paths["holdout_cases"]["path"])
    answer_key = verifier.load_json(root / paths["holdout_answer_key"]["path"])
    return {
        "protocol": protocol,
        "old": old,
        "training": (training_cases, training_answers, attribution),
        "holdout_cases": holdout_cases["cases"],
        "answer_key": answer_key["answers"],
    }


def rollback_drill(protocol, old_version, accepted_version, old_summary, accepted_evaluation):
    """Apply the accepted candidate on a simulated human decision, then show that a triggered
    rollback restores the old version id and rule document digest."""
    old_digest = verifier.version_digest(old_version)
    protocol_sha = verifier.protocol_sha256()
    state = lifecycle.initial_state(old_version)
    drill = {
        "schema": "harness.ver02.rollback_drill/v1",
        "old_version_id": old_version["id"],
        "old_digest": old_digest,
        "candidate_id": accepted_version["id"],
        "candidate_digest": verifier.version_digest(accepted_version),
        "initial_active": {"id": state["active"]["id"], "digest": state["active"]["digest"]},
    }
    simulated_decision = {
        "kind": "human_decision",
        "decision": "approve",
        "decided_by": "rollback-drill-human (simulated)",
        "simulated": True,
        "protocol_sha256": protocol_sha,
        "note": "drill only: not a production enablement",
    }
    # 1. auto_adopt is refused
    auto = decisions.auto_adopt(protocol, {"candidate_id": accepted_version["id"]})
    drill["auto_adopt"] = auto
    # 1b. a simulated decision cannot enable a version in production
    production_attempt = lifecycle.apply_candidate(
        state, accepted_version, simulated_decision, protocol_sha, production=True
    )
    drill["production_attempt_with_simulated_decision"] = {
        "applied": production_attempt["applied"],
        "production_enabled": production_attempt["production_enabled"],
        "problems": production_attempt["problems"],
        "active_unchanged": production_attempt["state"]["active"]["digest"] == old_digest,
    }
    # 2. apply on the simulated non-production decision
    applied = lifecycle.apply_candidate(
        state, accepted_version, simulated_decision, protocol_sha, production=False
    )
    mid = applied["state"]
    drill["apply"] = {
        "applied": applied["applied"],
        "production_enabled": applied["production_enabled"],
        "previous_id": applied.get("previous_id"),
        "active_id": mid["active"]["id"],
        "active_digest": mid["active"]["digest"],
        "changed_from_old": mid["active"]["digest"] != old_digest,
    }
    # 3. post-enablement observation: a simulated severe missed-verification increase
    base_rows = accepted_evaluation["rows"]["candidate"]
    failing = [r for r in base_rows if r["expected"] == "fail" and r["verdict"] == "fail"]
    critical_ids = {r["case_id"] for r in failing if r["critical"]}
    normal_ids = {r["case_id"] for r in failing if not r["critical"]}
    # Regress two critical failing cases and one normal failing case to pass: a
    # post-enablement severe missed-verification increase.
    to_flip = set(sorted(critical_ids)[:2]) | set(sorted(normal_ids)[:1])
    regression_rows = []
    for row in base_rows:
        row = dict(row)
        if row["case_id"] in to_flip:
            outcome = verifier.classify(row["expected"], row["critical"], "pass")
            row.update({
                "verdict": "pass",
                "loss": outcome["loss"],
                "weight": outcome["weight"],
                "missed_verification": outcome["missed_verification"],
                "missed_critical": outcome["missed_critical"],
                "false_reject": outcome["false_reject"],
                "escalated": outcome["escalated"],
                "error": outcome["error"],
            })
        regression_rows.append(row)
    regression_rows.sort(key=lambda r: r["case_id"])
    if len(to_flip) < 3 or len(to_flip & critical_ids) < 2:
        raise SystemExit("rollback drill could not find two critical failing cases to regress")
    regression_summary = verifier.summarize(regression_rows, protocol["budget"]["human_minutes_per_escalation"])
    regression_delta = verifier.delta_between(
        old_summary, regression_summary, protocol["budget"]["human_minutes_per_escalation"]
    )
    triggers = lifecycle.rollback_triggers(
        protocol, protocol_sha, old_summary, regression_summary, regression_delta,
        expected_protocol_sha=protocol_sha,
    )
    drill["observation"] = {
        "simulated": True,
        "description": "post-enablement re-measurement where two critical and one normal failing holdout case now pass without verification",
        "old_missed_critical": old_summary["counts"]["missed_critical"],
        "candidate_missed_critical": regression_summary["counts"]["missed_critical"],
        "delta": regression_delta,
        "triggers_fired": triggers,
    }
    # 4. rollback on the fired trigger
    rolled = lifecycle.rollback(mid, triggers, protocol, protocol_sha, protocol_sha)
    final_state = rolled["state"]
    drills_refused = []
    no_trigger = lifecycle.rollback(mid, [], protocol, protocol_sha, protocol_sha)
    drills_refused.append({"case": "no trigger", "rolled_back": no_trigger["rolled_back"],
                           "problems": no_trigger["problems"],
                           "active_unchanged": no_trigger["state"]["active"]["digest"] == mid["active"]["digest"]})
    mismatch = lifecycle.rollback(mid, ["protocol_sha256_mismatch"], protocol, protocol_sha, "0" * 64)
    drills_refused.append({"case": "protocol mismatch", "rolled_back": mismatch["rolled_back"],
                           "problems": mismatch["problems"],
                           "active_unchanged": mismatch["state"]["active"]["digest"] == mid["active"]["digest"]})
    drill["rollback"] = {
        "rolled_back": rolled["rolled_back"],
        "from_id": rolled.get("rolled_back_from"),
        "restored_id": rolled.get("restored_id"),
        "restored_digest": rolled.get("restored_digest"),
        "trigger_codes": rolled["trigger_codes"],
        "final_active_id": final_state["active"]["id"],
        "final_active_digest": final_state["active"]["digest"],
        "problems": rolled["problems"],
    }
    drill["refused"] = drills_refused
    drill["state_checks"] = lifecycle.check_state(final_state)
    drill["restores_old_digest"] = (
        rolled["rolled_back"]
        and final_state["active"]["id"] == old_version["id"]
        and final_state["active"]["digest"] == old_digest
        and not drill["state_checks"]
    )
    drill["final_state"] = final_state
    return drill


def run(root=HERE, out=None):
    root = Path(root)
    out = Path(out) if out else root / "results"
    inputs = load_inputs(root)
    protocol = inputs["protocol"]
    old = inputs["old"]
    training_cases, training_answers, attribution = inputs["training"]
    holdout_cases = inputs["holdout_cases"]
    answer_key = inputs["answer_key"]

    disjoint = verifier.disjointness(training_cases["cases"], holdout_cases)
    versions, derivation = derive.derive_candidates(root, protocol, base=old,
                                                    training=(training_cases, training_answers, attribution))
    candidate_ids = sorted(versions)
    budget_check = check_budget(protocol, candidate_ids, len(holdout_cases))

    results = {
        "protocol_sha256": verifier.protocol_sha256(root / "protocol.json"),
        "disjointness": disjoint,
        "budget_check": budget_check,
        "derivation": derivation,
        "candidates": {},
    }
    verifier.write_json(out / "derivation.json", derivation)
    for cid in candidate_ids:
        verifier.write_json(out / "candidates" / (cid + ".json"), versions[cid])

    if budget_check["ok"] and disjoint["disjoint"]:
        holdout_answers_by_id = {cid: dict(val) for cid, val in answer_key.items()}
        for cid in candidate_ids:
            evaluation = blind.run_candidate(
                protocol, old, versions[cid], holdout_cases, holdout_answers_by_id,
                protocol["budget"]["human_minutes_per_escalation"],
            )
            evaluation["disjoint"] = disjoint["disjoint"]
            evaluation["sealed_before_unblinding"] = True
            evaluation["expected_old_version_id"] = old["id"]
            outcome = decisions.evaluate_candidate(protocol, evaluation)
            verifier.write_json(out / "evaluations" / (cid + ".json"), evaluation)
            verifier.write_json(out / "decisions" / (cid + ".json"), outcome)
            human_minutes = evaluation["new_summary"]["human_minutes"]
            within_minutes = human_minutes <= protocol["budget"]["max_human_minutes_per_candidate"]
            results["candidates"][cid] = {
                "digest": verifier.version_digest(versions[cid]),
                "outcome": outcome["outcome"],
                "promote_eligible": outcome["promote_eligible"],
                "production_enabled": outcome["production_enabled"],
                "human_decision_required": outcome["human_decision_required"],
                "reasons": outcome["reasons"],
                "old_summary": evaluation["old_summary"],
                "new_summary": evaluation["new_summary"],
                "delta": evaluation["delta"],
                "human_minutes_within_budget": within_minutes,
            }

    accepted = sorted(cid for cid, row in results["candidates"].items()
                      if row["outcome"] == "promote_eligible")
    rejected = sorted(cid for cid, row in results["candidates"].items()
                      if row["outcome"] == "rejected")
    not_promoted = sorted(cid for cid, row in results["candidates"].items()
                          if row["outcome"] == "cannot_promote")

    # auto_adopt is refused for the accepted candidate (or, when none, the first candidate)
    auto_target = accepted[0] if accepted else (candidate_ids[0] if candidate_ids else None)
    auto_record = decisions.auto_adopt(protocol, {"candidate_id": auto_target})
    verifier.write_json(out / "auto-adopt.json", auto_record)

    drill = None
    if accepted:
        accepted_id = accepted[0]
        drill = rollback_drill(
            protocol, old, versions[accepted_id],
            results["candidates"][accepted_id]["old_summary"],
            verifier.load_json(out / "evaluations" / (accepted_id + ".json")),
        )
        # public drill record without the full state copy is emitted separately below
        verifier.write_json(out / "rollback-drill.json", drill)
        verifier.write_json(out / "rollback-drill.state.json", drill["final_state"])

    derivation["protocol_sha256"] = results["protocol_sha256"]
    verifier.write_json(out / "derivation.json", derivation)
    auto_record["protocol_sha256"] = results["protocol_sha256"]
    verifier.write_json(out / "auto-adopt.json", auto_record)
    if drill is not None:
        drill["protocol_sha256"] = results["protocol_sha256"]
        verifier.write_json(out / "rollback-drill.json", drill)
    summary = {
        "schema": SCHEMA_SUMMARY,
        "issue": 158,
        "protocol_sha256": results["protocol_sha256"],
        "old_version": {"id": old["id"], "digest": verifier.version_digest(old)},
        "disjointness": disjoint,
        "budget_check": budget_check,
        "candidates_total": len(candidate_ids),
        "accepted": accepted,
        "rejected": rejected,
        "cannot_promote": not_promoted,
        "auto_adopt": auto_record,
        "rollback_ok": bool(drill and drill["restores_old_digest"]),
        "rollback": None if drill is None else {
            "candidate_id": drill["candidate_id"],
            "old_digest": drill["old_digest"],
            "candidate_digest": drill["candidate_digest"],
            "applied": drill["apply"],
            "triggers_fired": drill["observation"]["triggers_fired"],
            "rollback": drill["rollback"],
            "restores_old_digest": drill["restores_old_digest"],
        },
        "candidates": results["candidates"],
        "derivation": derivation,
    }
    verifier.write_json(out / "summary.json", summary)
    return summary


def main():
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(HERE / "results"))
    args = parser.parse_args()
    summary = run(HERE, args.out)
    print(json.dumps({
        "candidates": summary["candidates_total"],
        "accepted": summary["accepted"],
        "rejected": summary["rejected"],
        "cannot_promote": summary["cannot_promote"],
        "rollback_ok": summary["rollback_ok"],
    }))


if __name__ == "__main__":
    main()
