#!/usr/bin/env python3
"""VER-02 (#158): frozen protocol, rule-version evaluator and metrics for blind testing verifier
rule candidates on a verifier-side holdout.

Standard library Python only; no wall clock, no network, no model calls, never the real ~/.harness.
"""
from __future__ import annotations

import hashlib
import json
import os
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROTOCOL_PATH = HERE / "protocol.json"

VERDICT_LABELS = ("pass", "fail", "insufficient")

# Loss weights; protocol.json `loss_order` is the frozen copy and a test holds them equal.
LOSS_WEIGHTS = {
    "missed_verification_critical": 5,
    "missed_verification": 4,
    "false_reject": 3,
    "escalated_failure": 2,
    "unnecessary_escalation": 2,
    "denied_insufficient_as_fail": 1,
    "correct": 0,
    "unknown_expected": 0,
}

_MISSING = object()


def load_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, doc):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(doc, indent=2, ensure_ascii=False) + "\n"
    handle = tempfile.NamedTemporaryFile(
        "w", encoding="utf-8", dir=path.parent, prefix="." + path.name + ".", suffix=".tmp", delete=False
    )
    try:
        handle.write(payload)
        handle.close()
        os.replace(handle.name, path)
    except BaseException:
        try:
            handle.close()
        except OSError:
            pass
        try:
            os.unlink(handle.name)
        except OSError:
            pass
        raise


def canonical_json(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def sha256_text(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def load_protocol(path=None):
    return load_json(path or PROTOCOL_PATH)


def protocol_sha256(path=None):
    return sha256_file(path or PROTOCOL_PATH)


def verify_frozen_inputs(protocol, root=None):
    """Return a list of problems: a frozen input is missing or its sha256 differs from protocol."""
    root = Path(root or HERE)
    problems = []
    for name, entry in protocol["inputs"].items():
        path = root / entry["path"]
        if not path.is_file():
            problems.append(name + ": missing " + entry["path"])
            continue
        digest = sha256_file(path)
        if digest != entry["sha256"]:
            problems.append(name + ": sha256 " + digest + " != frozen " + entry["sha256"])
    return problems


# --- rule evaluation ---------------------------------------------------------------------------

def _lookup(context, field):
    return context.get(field, _MISSING)


def _is_missing(value):
    return value is _MISSING or value is None


def match_condition(condition, context):
    if "all" in condition:
        return all(match_condition(part, context) for part in condition["all"])
    if "any" in condition:
        return any(match_condition(part, context) for part in condition["any"])
    if "not" in condition:
        return not match_condition(condition["not"], context)
    value = _lookup(context, condition["field"])
    op = condition["op"]
    if op == "missing":
        return _is_missing(value)
    if op == "present":
        return not _is_missing(value)
    if _is_missing(value):
        return False
    if op == "eq":
        return value == condition["value"]
    if op == "ne":
        return value != condition["value"]
    if op == "in":
        return value in condition["value"]
    if op in ("gt", "ge", "lt", "le"):
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            return False
        other = condition["value"]
        return {
            "gt": value > other,
            "ge": value >= other,
            "lt": value < other,
            "le": value <= other,
        }[op]
    raise ValueError("unknown op: " + repr(op))


def check_rule_version(version):
    """Return a list of structural problems with a rule version document."""
    problems = []
    if version.get("schema") != "harness.ver02.rule_version/v1":
        problems.append("bad schema")
    if not isinstance(version.get("id"), str) or not version.get("id"):
        problems.append("missing id")
    if version.get("default_verdict") not in VERDICT_LABELS:
        problems.append("bad default_verdict")
    rules = version.get("rules")
    if not isinstance(rules, list):
        problems.append("rules is not a list")
        return problems
    seen = set()
    for index, rule in enumerate(rules):
        where = "rule[%d]" % index
        rid = rule.get("id")
        if not isinstance(rid, str) or not rid:
            problems.append(where + ": missing id")
        elif rid in seen:
            problems.append(where + ": duplicate id " + rid)
        else:
            seen.add(rid)
        if not isinstance(rule.get("priority"), int) or isinstance(rule.get("priority"), bool):
            problems.append(where + ": priority must be an int")
        if not isinstance(rule.get("when"), dict):
            problems.append(where + ": when must be a condition")
        if rule.get("verdict") not in VERDICT_LABELS:
            problems.append(where + ": bad verdict " + repr(rule.get("verdict")))
    return problems


def evaluate(version, case):
    """Evaluate one rule version on one case. First matching rule by (priority, id) wins; else
    the version's default_verdict. Deterministic and read-only."""
    context = {
        "case_id": case.get("case_id"),
        "fingerprint": case.get("fingerprint"),
        "task": case.get("task"),
    }
    context.update(case.get("checks") or {})
    rules = sorted(version.get("rules", []), key=lambda rule: (rule["priority"], rule["id"]))
    for rule in rules:
        if match_condition(rule["when"], context):
            return {"verdict": rule["verdict"], "rule": rule["id"]}
    return {"verdict": version["default_verdict"], "rule": None}


def version_digest(version):
    return sha256_text(canonical_json(version))


# --- outcomes, loss classes and metrics --------------------------------------------------------

def classify(expected, critical, actual, loss_order=None):
    """Classify one verdict against the expected answer, without any version identity."""
    weights = loss_order or LOSS_WEIGHTS
    outcome = {
        "loss": "correct",
        "weight": 0,
        "missed_verification": False,
        "missed_critical": False,
        "false_reject": False,
        "escalated": actual == "insufficient",
        "error": False,
        "determinate": True,
    }
    if expected not in VERDICT_LABELS:
        outcome["loss"] = "unknown_expected"
        outcome["determinate"] = False
        return outcome
    if expected == "pass":
        if actual == "pass":
            return outcome
        if actual == "insufficient":
            outcome["loss"] = "unnecessary_escalation"
        else:
            outcome["loss"] = "false_reject"
            outcome["false_reject"] = True
    elif expected == "fail":
        if actual == "fail":
            return outcome
        if actual == "pass":
            outcome["loss"] = "missed_verification_critical" if critical else "missed_verification"
            outcome["missed_verification"] = True
            outcome["missed_critical"] = bool(critical)
        else:
            outcome["loss"] = "escalated_failure"
    else:  # expected == "insufficient"
        if actual == "insufficient":
            return outcome
        if actual == "pass":
            outcome["loss"] = "missed_verification"
            outcome["missed_verification"] = True
        else:
            outcome["loss"] = "denied_insufficient_as_fail"
    outcome["weight"] = weights[outcome["loss"]]
    outcome["error"] = outcome["weight"] > 0
    return outcome


def rate(count, total):
    if total <= 0:
        return {"unknown": "no cases"}
    return count / float(total)


def summarize(rows, human_minutes_per_escalation=0.0):
    """Aggregate judged rows (each: expected, critical, verdict, loss, weight, ...)."""
    total = len(rows)
    counts = {
        "correct": 0,
        "missed_verification": 0,
        "missed_critical": 0,
        "false_reject": 0,
        "escalated": 0,
        "escalated_failure": 0,
        "unnecessary_escalation": 0,
        "denied_insufficient_as_fail": 0,
        "unknown_expected": 0,
        "errors": 0,
    }
    weighted_loss = 0
    for row in rows:
        if row["loss"] == "correct":
            counts["correct"] += 1
        if row.get("missed_verification"):
            counts["missed_verification"] += 1
        if row.get("missed_critical"):
            counts["missed_critical"] += 1
        if row.get("false_reject"):
            counts["false_reject"] += 1
        if row.get("escalated"):
            counts["escalated"] += 1
        if row.get("loss") == "escalated_failure":
            counts["escalated_failure"] += 1
        if row.get("loss") == "denied_insufficient_as_fail":
            counts["denied_insufficient_as_fail"] += 1
        if row.get("loss") == "unnecessary_escalation":
            counts["unnecessary_escalation"] += 1
        if row.get("loss") == "unknown_expected":
            counts["unknown_expected"] += 1
        if row.get("error"):
            counts["errors"] += 1
        weighted_loss += row.get("weight", 0)
    determinate = total - counts["unknown_expected"]
    if total > 0:
        rates = {
            "missed_verification": rate(counts["missed_verification"], total),
            "missed_critical": rate(counts["missed_critical"], total),
            "false_reject": rate(counts["false_reject"], total),
            "human_escalation": rate(counts["escalated"], total),
            "denied_insufficient_as_fail": rate(counts["denied_insufficient_as_fail"], total),
            "error": rate(counts["errors"], total),
        }
    else:
        rates = {"unknown": "no cases"}
    return {
        "cases_total": total,
        "determinate": determinate,
        "counts": counts,
        "rates": rates,
        "weighted_loss": weighted_loss,
        "human_minutes": counts["escalated"] * float(human_minutes_per_escalation),
    }


def metric_from_summary(summary, key):
    value = summary["rates"].get(key) if isinstance(summary.get("rates"), dict) else None
    if isinstance(value, dict):
        return None
    return value


def disjointness(training_cases, holdout_cases):
    """Prove the holdout is disjoint from every case the candidate was derived from."""
    training_ids = {c["case_id"] for c in training_cases}
    holdout_ids = {c["case_id"] for c in holdout_cases}
    training_fps = {c["fingerprint"] for c in training_cases}
    holdout_fps = {c["fingerprint"] for c in holdout_cases}
    id_overlap = sorted(training_ids & holdout_ids)
    fingerprint_overlap = sorted(training_fps & holdout_fps)
    return {
        "training_cases": len(training_cases),
        "holdout_cases": len(holdout_cases),
        "id_overlap": id_overlap,
        "fingerprint_overlap": fingerprint_overlap,
        "disjoint": not id_overlap and not fingerprint_overlap,
    }


def delta_between(old_summary, new_summary, human_minutes_per_escalation):
    def difference(a, b):
        if a is None or b is None:
            return None
        return round(a - b, 12)

    old_rates = old_summary.get("rates") if isinstance(old_summary.get("rates"), dict) else {}
    new_rates = new_summary.get("rates") if isinstance(new_summary.get("rates"), dict) else {}

    def get_rate(rates, key):
        value = rates.get(key)
        return None if isinstance(value, dict) or value is None else value

    return {
        "missed_verification_count": new_summary["counts"]["missed_verification"]
        - old_summary["counts"]["missed_verification"],
        "missed_verification_rate": difference(
            get_rate(new_rates, "missed_verification"), get_rate(old_rates, "missed_verification")
        ),
        "missed_critical_count": new_summary["counts"]["missed_critical"]
        - old_summary["counts"]["missed_critical"],
        "missed_critical_rate": difference(
            get_rate(new_rates, "missed_critical"), get_rate(old_rates, "missed_critical")
        ),
        "false_reject_count": new_summary["counts"]["false_reject"] - old_summary["counts"]["false_reject"],
        "false_reject_rate": difference(
            get_rate(new_rates, "false_reject"), get_rate(old_rates, "false_reject")
        ),
        "human_escalation_count": new_summary["counts"]["escalated"] - old_summary["counts"]["escalated"],
        "human_escalation_rate": difference(
            get_rate(new_rates, "human_escalation"), get_rate(old_rates, "human_escalation")
        ),
        "human_minutes": round(
            new_summary["counts"]["escalated"] * human_minutes_per_escalation
            - old_summary["counts"]["escalated"] * human_minutes_per_escalation,
            12,
        ),
        "errors": new_summary["counts"]["errors"] - old_summary["counts"]["errors"],
        "denied_insufficient_as_fail_count": new_summary["counts"]["denied_insufficient_as_fail"]
        - old_summary["counts"]["denied_insufficient_as_fail"],
        "denied_insufficient_as_fail_rate": difference(
            get_rate(new_rates, "denied_insufficient_as_fail"), get_rate(old_rates, "denied_insufficient_as_fail")
        ),
        "weighted_loss": new_summary["weighted_loss"] - old_summary["weighted_loss"],
    }
