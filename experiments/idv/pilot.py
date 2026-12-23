"""Read-only IDV replay: binding, per-item three-state verdicts, invalidation and recheck.

Pins are `(digest(contract), digest(manifest))` for a manifest-bound claim: the verifier
pins the target manifest (idv.manifest/v1) separately from what was observed, passes it as
`manifest` and the claim's `targets` must equal the manifest's targets. For the original
idv.claim/v1 form without a manifest the second pin is `digest(claim["targets"])`.

Actor names and pins here are simulated labels, not credentials. No verifier-side file
is read from here: the caller supplies the claim, contract, pins and manifest.
"""
import argparse
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import re
import sys

from fixture import sample

CONTRACT = json.loads(Path(__file__).with_name("contract.json").read_text())
ORDER = ("web", "api", "quote")
MANIFEST_SCHEMA = "idv.manifest/v1"


def digest(value):
    raw = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(raw.encode()).hexdigest()


def _sha(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{40}", value) is not None


def build_manifest(task, environment, targets, pinned_at):
    """The target manifest pinned at delivery: the target SHAs are declared at delivery,
    never inferred from what an observation later happened to see."""
    return {"schema": MANIFEST_SCHEMA, "task": task, "environment": environment,
            "targets": {key: targets[key] for key in ("web", "api")}, "pinned_at": pinned_at}


def _manifest_ok(manifest, contract):
    return (isinstance(manifest, dict)
            and manifest.get("schema") == MANIFEST_SCHEMA
            and manifest.get("task") == contract["task"]
            and manifest.get("environment") == contract["environment"]
            and isinstance(manifest.get("targets"), dict)
            and set(manifest["targets"]) == {"web", "api"}
            and all(_sha(value) for value in manifest["targets"].values()))


def _binding(claim, contract, pins, manifest):
    """Check pins, contract schema, manifest and claim identity. Returns targets or None."""
    if (not isinstance(claim, dict) or not isinstance(contract, dict)
            or not isinstance(pins, tuple) or len(pins) != 2
            or contract.get("schema") != "idv.contract/v1"
            or pins[0] != digest(contract)
            or claim.get("schema") not in ("idv.claim/v1", "idv.claim/v2")
            or claim.get("task") != contract.get("task")
            or claim.get("environment") != contract.get("environment")):
        return None
    targets = claim.get("targets")
    if manifest is not None:
        if not _manifest_ok(manifest, contract) or pins[1] != digest(manifest):
            return None
        if not isinstance(targets, dict) or targets != manifest["targets"]:
            return None
        return targets
    if claim.get("schema") != "idv.claim/v1" or "manifest" in claim:
        return None
    if (not isinstance(targets, dict) or set(targets) != {"web", "api"}
            or not all(_sha(value) for value in targets.values())
            or pins[1] != digest(targets)):
        return None
    return targets


def evaluate(claim, contract, pins, now, manifest=None):
    """Evaluate a claim at instant `now` (simulated seconds).

    Three states, priority fail > insufficient > pass. With `manifest` (idv.manifest/v1,
    the verifier-pinned target manifest) the second pin is digest(manifest) and the claim's
    targets must equal the manifest's targets; without it the claim is the original
    idv.claim/v1 bound by digest(targets). `contract=None` (an old task without a contract)
    is unevaluated. Evaluation is read-only and the report carries no raw observation text
    (source, actor, environment) beyond the fixed evidence ids and digests.
    """
    if contract is None:
        return {"result": "unevaluated"}
    targets = _binding(claim, contract, pins, manifest)
    if targets is None:
        return {"result": "insufficient", "reason": "binding", "recheck": list(ORDER),
                "closed_state_unchanged": True}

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
              or (key != "quote" and (versions.get(key) != row["value"]
                                      or not _sha(row["value"])))):
            reason = "scope"
        elif key == "quote" and versions != targets:
            # The quote was computed from a different pair than the pinned targets:
            # web and api can each pass while the observed pair is inconsistent.
            status = "fail"
            reason = "incompatible"
        else:
            status = "pass" if row["value"] == expected else "fail"
            reason = "match" if status == "pass" else "mismatch"
        checks[key] = dict(result=status, reason=reason, expected=expected,
                           observed=row.get("value"), evidence=row.get("evidence"))
    states = {c["result"] for c in checks.values()}
    return dict(schema="idv.report/v1", task=claim["task"], contract=pins[0],
                manifest=pins[1], observations=digest(observations), at=now,
                result=next(s for s in ("fail", "insufficient", "pass") if s in states),
                checks=checks, recheck=[k for k in ORDER if checks[k]["result"] != "pass"],
                closed_state_unchanged=True)


def recheck_only(report, fixed_versions):
    """After a redeploy to the target, re-run only the checks listed in report['recheck'].

    `fixed_versions` maps each rechecked check name to the value now observed there: the
    target SHA for `api`, the fresh quote for `quote`. Checks that already passed stay as
    they were; the input report is never modified; the returned delivery record preserves
    `first_failure` from the first report and names `rechecked` and `fixed_versions`.
    """
    first = deepcopy(report)
    kept = deepcopy(first.get("checks", {}))
    todo = list(first.get("recheck", []))
    checks = dict(kept)
    for key in todo:
        expected = kept.get(key, {}).get("expected")
        observed = fixed_versions.get(key) if isinstance(fixed_versions, dict) else None
        ok = (observed is not None and type(observed) is type(expected) and observed == expected)
        checks[key] = dict(result="pass" if ok else "fail",
                           reason="match" if ok else "mismatch",
                           expected=expected, observed=observed,
                           evidence=kept.get(key, {}).get("evidence"))
    states = {c["result"] for c in checks.values()}
    record = dict(schema="idv.report/v1", task=first.get("task"),
                  contract=first.get("contract"), manifest=first.get("manifest"),
                  observations=first.get("observations"), at=first.get("at"),
                  result=next(s for s in ("fail", "insufficient", "pass") if s in states),
                  checks=checks,
                  recheck=[k for k in ORDER if checks[k]["result"] != "pass"],
                  closed_state_unchanged=True,
                  rechecked=todo,
                  fixed_versions={k: fixed_versions[k] for k in todo if k in fixed_versions})
    if first.get("result") != "pass":
        record["first_failure"] = {
            "result": first.get("result"),
            "checks": {k: {"result": v.get("result"), "reason": v.get("reason")}
                       for k, v in kept.items() if v.get("result") != "pass"},
            "recheck": first.get("recheck", []),
            "at": first.get("at"),
        }
    return record


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--fixed", action="store_true")
    args = parser.parse_args()
    claim = sample(args.fixed)
    report = evaluate(claim, CONTRACT, (digest(CONTRACT), digest(claim["targets"])), 1000)
    print(report["result"], "recheck:", ", ".join(report["recheck"]) or "none", file=sys.stderr)
    print(json.dumps(report, indent=2))
