"""VER-01 (#157): adapt the committed independent-verdict records in `experiments/idv/` into VER-01.

Read-only and offline: it reads the IDV holdout answer key, the two blind rounds and the repair
record, and turns them into a `ver01.stream/v1` document plus provenance. It never runs the IDV
scripts and never rewrites the IDV files.

Mapping (stated so a reader can check it):

  * one verifier rule version, `idv-blind-v1` (the frozen contract v1 and the pilot's evaluate
    rules). The two blind rounds are two isolated runs of the same rules: round 1 is the original
    verification, round 2 is the recorded `recheck` of the same item.
  * the answer key is the independent truth (`valid` -> pass, `error` -> fail, `insufficient` ->
    no right/wrong). A feedback row is emitted only where round 1 disagreed with that truth:
    an independent re-verdict. With the committed 24/24 hits there are none, so the error rate
    has a zero denominator and is reported as null (unknown), never 0.
  * the IDV records carry no cost and no escalation answer; both stay unknown.
  * the repair record (H04 failed then passed after the delivery was fixed) is NOT a
    re-verification of the same artifact and is reported separately, not as agreement or error.
"""
from __future__ import annotations

from pathlib import Path
import re

from common import read_json, sha256_file

IDV_DIR = Path(__file__).resolve().parent.parent / "idv" / "verifier"
ROUND_FILES = (("results/blind-round1.json", 1000), ("results/blind-round2.json", 2000))
REPAIR_FILE = "results/repair.json"
CONTRACT_FILE = "frozen-contract.json"
ANSWER_KEY = "holdout/answer-key.json"
CASES_FILE = "holdout/cases.json"
VERSION = "idv-blind-v1"
TRUTH_BY_KIND = {"valid": "pass", "error": "fail", "insufficient": "insufficient"}


def item_id(case_id):
    return re.sub(r"[^a-z0-9]+", "-", case_id.lower()).strip("-")


def _evidence(report):
    checks = report.get("checks") or {}
    evidence_ids = sorted({check.get("evidence") for check in checks.values()
                           if isinstance(check, dict) and check.get("evidence")})
    return [{"evidence_id": eid, "kind": "idv_observation", "usable": True} for eid in evidence_ids]


def build():
    """Return `(stream, provenance)` from the committed IDV records."""
    frozen = read_json(IDV_DIR / CONTRACT_FILE)
    key = {row["id"]: row for row in read_json(IDV_DIR / ANSWER_KEY)["cases"]}
    round1 = read_json(IDV_DIR / ROUND_FILES[0][0])
    round2 = read_json(IDV_DIR / ROUND_FILES[1][0])
    repair = read_json(IDV_DIR / REPAIR_FILE)
    second = {case["id"]: case for case in round2["cases"]}
    contract_version = "idv-contract-%s" % frozen.get("contract_version", "v1")

    items, verifications, feedbacks = [], [], []
    truth_by_item = {}
    evidence_by_item = {}
    for case in round1["cases"]:
        case_id = case["id"]
        iid = item_id(case_id)
        report = case.get("report") or {}
        # H12-replaced-contract has no report checks: the frozen contract pin refused the replaced
        # contract before evaluating. Its verdict is the binding refusal, never a pass/fail.
        got = report.get("result") or case["got"].get("result")
        if report.get("reason") == "binding":
            got = "insufficient"
        truth_kind = key[case_id]["kind"]
        truth = TRUTH_BY_KIND[truth_kind]
        truth_by_item[iid] = {"case_id": case_id, "kind": truth_kind, "expected": truth}
        evidence = _evidence(report)
        evidence_by_item[iid] = [e["evidence_id"] for e in evidence]
        recheck_case = second.get(case_id)
        recheck_report = (recheck_case or {}).get("report") or {}
        recheck = recheck_report.get("result") or ((recheck_case or {}).get("got") or {}).get("result")
        items.append({"item_id": iid, "contract_version": contract_version})
        verifications.append({
            "verification_id": "V-%s" % iid,
            "item_id": iid,
            "verifier_version": VERSION,
            "verdict": got,
            "contract_version": contract_version,
            "evidence": [e["evidence_id"] for e in evidence],
            "cost": None,
            "escalated": None,
            "recheck": recheck,
        })
        if got != truth and truth_kind != "insufficient":
            feedbacks.append({
                "feedback_id": "IDV-%s" % iid,
                "source": "independent_verdict",
                "item_id": iid,
                "verifier_version": VERSION,
                "at": 1000,
                "content": "Independent verdict on %s: verifier said %s, answer key says %s (%s)" % (
                    case_id, got, truth, key[case_id].get("note", "")),
                "claim": {"reverdict": truth},
                "evidence": evidence,
            })
        elif truth_kind == "insufficient" and got != "insufficient":
            feedbacks.append({
                "feedback_id": "IDV-%s" % iid,
                "source": "independent_verdict",
                "item_id": iid,
                "verifier_version": VERSION,
                "at": 1000,
                "content": "Independent verdict on %s: verifier said %s, answer key says insufficient (%s)" % (
                    case_id, got, key[case_id].get("note", "")),
                "claim": {"reverdict": "insufficient"},
                "evidence": [],
            })
    feedbacks.sort(key=lambda row: (row["at"], row["feedback_id"]))
    stream = {
        "schema": "ver01.stream/v1",
        "seed": None,
        "versions": [VERSION],
        "items": items,
        "verifications": verifications,
        "feedbacks": feedbacks,
    }
    provenance = {
        "source": "experiments/idv/verifier (committed records, read-only)",
        "files": {relative: sha256_file(IDV_DIR / relative) for relative in
                  (CONTRACT_FILE, ANSWER_KEY, CASES_FILE, ROUND_FILES[0][0], ROUND_FILES[1][0], REPAIR_FILE)},
        "version": VERSION,
        "contract_version": contract_version,
        "truth_by_item": truth_by_item,
        "evidence_by_item": evidence_by_item,
        "round_hits": {"round1": round1.get("hits"), "round2": round2.get("hits"),
                       "total": (round1.get("hits") or 0) + (round2.get("hits") or 0)},
        "binding_refusals": [
            {"verification_id": "V-%s" % item_id(case["id"]), "item_id": item_id(case["id"]),
             "reason": "binding", "verdict": "insufficient"}
            for case in round1["cases"] if (case.get("report") or {}).get("reason") == "binding"],
        "repair": {
            "case": repair.get("case"),
            "item_id": item_id(repair.get("case", "")),
            "first_failure": (repair.get("first_failure") or {}).get("result"),
            "final": (repair.get("final") or {}).get("result"),
            "ok": repair.get("ok"),
            "counts_as_reverification": False,
            "reason": "the repair re-verifies a changed delivery, not the same artifact; "
                      "it is a repair scenario, not a recheck agreement or a verifier error",
        },
        "note": "the IDV records carry no cost, no escalation answer and no second verdict "
                "different from round 1; those stay unknown, and the error rate has a zero "
                "denominator so its value is null, not 0.",
    }
    return stream, provenance
