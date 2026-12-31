"""Target-side interpreter for an opted-in revision rule. No imported code."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ver-02"))
import verifier


def evaluate(pack, variant):
    case = verifier.load_json(pack / "case.json")
    candidate = verifier.load_json(pack / "candidate.json")
    expected = case["expected"]
    observed = {"wrong": case["observed"], "correct": expected, "missing": None}[variant]
    checks = {"verify_exit_code": 0}
    if observed is not None:
        observation = {"expected": expected, "observed": observed}
        checks.update(revision_matches=observed == expected,
                      evidence_digest=verifier.sha256_text(verifier.canonical_json(observation)))
    result = verifier.evaluate(candidate, {"case_id": case["case_id"], "checks": checks})
    if variant == "wrong" and result["rule"] != case["rule_id"]:
        raise ValueError("different rule rejected the mismatch")
    return result["verdict"]


if __name__ == "__main__":
    verdict = evaluate(Path(sys.argv[1]), sys.argv[2])
    print(verdict)
    sys.exit({"fail": 1, "pass": 0, "insufficient": 2}[verdict])
