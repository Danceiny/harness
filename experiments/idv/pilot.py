"""Read-only IDV public replay. Pins and actor names are simulated, not credentials."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

from fixture import sample

CONTRACT = json.loads(Path(__file__).with_name("contract.json").read_text())
ORDER = ("web", "api", "quote")


def digest(value):
    raw = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(raw.encode()).hexdigest()


def evaluate(claim, contract, pins, now):
    if contract is None:
        return {"result": "unevaluated"}
    targets = claim.get("targets")
    if (pins != (digest(contract), digest(targets))
            or contract.get("schema") != "idv.contract/v1"
            or claim.get("schema") != "idv.claim/v1"
            or claim.get("task") != contract["task"]
            or claim.get("environment") != contract["environment"]
            or not isinstance(targets, dict) or set(targets) != {"web", "api"}
            or not all(isinstance(v, str) and re.fullmatch("[0-9a-f]{40}", v)
                       for v in targets.values())):
        return {"result": "insufficient", "reason": "binding", "recheck": list(ORDER)}

    checks = {}
    observations = claim.get("observations")
    if not isinstance(observations, list):
        observations = []
    for key in ORDER:
        rule = contract["required"][key]
        rows = [r for r in observations if isinstance(r, dict) and r.get("id") == key]
        row = rows[0] if len(rows) == 1 else {}
        at = row.get("at")
        expected = rule.get("expected", targets.get(key))
        versions = row.get("versions")
        status = "insufficient"
        if any(checks[d]["result"] != "pass" for d in rule["depends"]):
            reason = "dependency"
        elif len(rows) != 1:
            reason = "missing" if not rows else "ambiguous"
        elif (not claim.get("builder") or row.get("actor") == claim["builder"]
              or row.get("actor") != contract["verifier"]
              or row.get("environment") != contract["environment"]
              or row.get("source") != rule["source"]
              or not isinstance(row.get("evidence"), str) or not row["evidence"]):
            reason = "provenance"
        elif type(at) is not int or not 0 <= now - at <= contract["max_age_seconds"]:
            reason = "time"
        elif (type(row.get("value")) is not type(expected)
              or not isinstance(versions, dict)
              or (key == "quote" and versions != targets)
              or (key != "quote" and (versions.get(key) != row["value"]
                                      or not re.fullmatch("[0-9a-f]{40}", row["value"])))):
            reason = "scope"
        else:
            status = "pass" if row["value"] == expected else "fail"
            reason = "match" if status == "pass" else "mismatch"
        checks[key] = dict(result=status, reason=reason, expected=expected,
                           observed=row.get("value"), evidence=row.get("evidence"))
    states = {c["result"] for c in checks.values()}
    return dict(schema="idv.report/v1", task=claim["task"], contract=pins[0],
                manifest=pins[1], observations=digest(observations), at=now,
                result=next(s for s in ("fail", "insufficient", "pass") if s in states),
                checks=checks, recheck=[k for k in ORDER if checks[k]["result"] != "pass"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixed", action="store_true")
    claim = sample(parser.parse_args().fixed)
    report = evaluate(claim, CONTRACT, (digest(CONTRACT), digest(claim["targets"])), 1000)
    print(report["result"], "recheck:", ", ".join(report["recheck"]) or "none", file=sys.stderr)
    print(json.dumps(report, indent=2))
