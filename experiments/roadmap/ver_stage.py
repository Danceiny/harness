"""Replay one injected verifier error, keeping it separate from IDV's recorded verdict."""
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "ver-01"), str(ROOT / "ver-02")]

from attribution import attribute
from common import sha256_json
from repro_cases import reproduce
import blind
import derive
import verifier


def sample(case_id, expected, observed):
    revision = {"expected": expected, "observed": observed}
    fingerprint = sha256_json(revision)
    checks = {"verify_exit_code": 0}
    if observed is not None:
        checks.update(evidence_digest=fingerprint, revision_matches=observed == expected)
    return {"case_id": case_id, "fingerprint": fingerprint, "checks": checks}


def reproduce_error(case, version, verdict):
    key = {"item_id": case["case_id"], "verifier_version": version}
    item = {"item_id": key["item_id"], "contract_version": "revision-equality/v1"}
    digest = case["checks"]["evidence_digest"]
    stream = {
        "schema": "ver01.stream/v1", "versions": [version], "items": [item],
        "verifications": [{
            **item, **key, "verification_id": "injected", "verdict": verdict,
            "evidence": [digest],
        }],
        "feedbacks": [{
            **key, "feedback_id": "revision-feedback", "source": "independent_verdict",
            "at": 1, "content": "Revision mismatch: " + digest,
            "claim": {"reverdict": "fail"},
            "evidence": [{"evidence_id": digest, "usable": True}],
        }],
    }
    repro, = reproduce(stream, attribute(stream))
    if not repro["reproduced"] or repro["kind"] != "false_accept" or repro["evidence"] != [digest]:
        raise ValueError("VER-01 did not reproduce the injected false acceptance")
    return repro


def replay(row):
    if not all(isinstance(row.get(k), str) and row[k].strip()
               for k in ("case_id", "expected", "observed")):
        raise ValueError("a case id and both revisions are required")
    case_id, expected, observed = row["case_id"], row["expected"], row["observed"]
    if expected == observed:
        raise ValueError("matching revisions cannot demonstrate a false acceptance")

    # Inject VER-02's old rules instead of changing IDV's original results.
    case = sample(case_id, expected, observed)
    old = verifier.load_json(ROOT / "ver-02/versions/old-v1.json")
    baseline = verifier.evaluate(old, case)
    repro = reproduce_error(case, old["id"], baseline["verdict"])
    fix = {
        "id": "revision-mismatch", "priority": 90, "verdict": "fail",
        "when": {"field": "revision_matches", "op": "eq", "value": False},
    }
    rules, _, _ = derive.build_rules(old, [{"case_id": repro["item_id"], "fix_rule": fix}])
    candidate = {
        "schema": old["schema"], "id": "revision-candidate", "rules": rules,
        "default_verdict": old["default_verdict"],
        "derived_from": {"attributed_errors": [repro["feedback_id"]], "training_cases": [case_id]},
    }
    result = verifier.evaluate(candidate, case)
    if result != {"verdict": "fail", "rule": fix["id"]}:
        raise ValueError("the attributed fix did not reject the original mismatch")

    # Independent controls exercise a different mismatch, a valid repair and missing evidence.
    controls = [
        sample("other", observed, expected),
        sample("repair", expected, expected),
        sample("missing", expected, None),
    ]
    if not verifier.disjointness([case], controls)["disjoint"]:
        raise ValueError("the regression case overlaps the controls")
    answers = {"other": {"expected": "fail", "critical": True},
               "repair": {"expected": "pass"}, "missing": {"expected": "insufficient"}}
    trial = blind.run_candidate(verifier.load_protocol(), old, candidate, controls, answers, 0)
    if trial["new_summary"]["counts"]["errors"] or trial["delta"]["missed_critical_count"] != -1:
        raise ValueError("candidate failed blind controls")
    return {
        **row, "candidate": candidate,
        "rule_id": result["rule"], "regression_id": "reg-" + repro["input_sha256"][:16],
        "verifier": {
            "classification": repro["kind"], "attribution_rule": repro["expected_rule"],
            "injected_version": repro["verifier_version"], "baseline": baseline["verdict"],
            "candidate": result["verdict"], "candidate_digest": trial["candidate_digest"],
            "controls": {r["case_id"]: r["verdict"] for r in trial["rows"]["candidate"]},
        },
    }


if __name__ == "__main__":
    print(json.dumps(replay(verifier.load_json(sys.argv[1])), sort_keys=True))
