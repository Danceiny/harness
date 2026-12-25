#!/usr/bin/env python3
"""VER-02 (#158) candidate derivation: turn attributed verifier errors into candidate rule
versions.

The candidate-author side reads ONLY the training split (cases, answers, attribution). It never
reads samples/holdout/; a test runs derive.py with the holdout directory removed to prove it.

Candidates produced from the frozen attribution:
  * cand-fix                - only the rules the attributed errors name (the honest fix)
  * cand-fix-plus-overreach - the fix plus one extrapolated rule (stale evidence -> fail, not
                              insufficient) to show the holdout catches over-reach
  * cand-memorize-old       - hardcodes the training case ids: "only memorize old cases"
  * cand-constant-reject    - one unconditional reject rule: "reject everything"
  * cand-escalate-all       - one unconditional insufficient rule (escalate everything)
"""
from __future__ import annotations

import copy

import verifier


def load_training(root):
    root = root / "samples" / "training"
    return (
        verifier.load_json(root / "cases.json"),
        verifier.load_json(root / "answers.json"),
        verifier.load_json(root / "attribution.json"),
    )


def dedupe_and_filter(attribution):
    """Keep only entries that count as verifier errors, dedupe on (case_id, class, rule_version)."""
    errors = []
    seen = set()
    duplicates = []
    for entry in attribution["entries"]:
        counts = entry.get("counts_as_verifier_error")
        if counts is None:
            counts = entry["class"] in attribution["counts_as_verifier_error"]
        if not counts:
            continue
        key = (entry["case_id"], entry["class"], entry["rule_version"])
        if key in seen:
            duplicates.append(entry["error_id"])
            continue
        seen.add(key)
        errors.append(entry)
    return errors, duplicates


def _rule_from_fix(fix):
    rule = {
        "id": fix["id"],
        "priority": fix["priority"],
        "when": copy.deepcopy(fix["when"]),
        "verdict": fix["verdict"],
    }
    replaces = fix.get("replaces")
    if replaces:
        rule["replaces"] = replaces
    return rule


def build_rules(base, errors, overrides=None):
    """Apply the attributed fixes to the base version's rules (a pure function of the
    attribution and the base version)."""
    overrides = overrides or {}
    rules = [copy.deepcopy(rule) for rule in base["rules"]]
    replaced = set()
    attributed_cases = set()
    for entry in errors:
        attributed_cases.add(entry["case_id"])
        fix = entry.get("fix_rule")
        if not fix:
            continue
        rule = _rule_from_fix(fix)
        if rule.get("replaces"):
            replaced.add(rule["replaces"])
            rules.append({k: v for k, v in rule.items() if k != "replaces"})
        else:
            rules.append(rule)
    kept = [rule for rule in rules if rule["id"] not in replaced]
    # overrides applied by id (used for statistical/risk variants)
    for rid, change in overrides.items():
        for rule in kept:
            if rule["id"] == rid:
                rule.update(change)
    kept.sort(key=lambda rule: (rule["priority"], rule["id"]))
    return kept, sorted(replaced), sorted(attributed_cases)


def derive_candidates(root, protocol=None, base=None, training=None):
    """Return {candidates: {id: version doc}, report: {...}} without reading the holdout."""
    protocol = protocol or verifier.load_protocol()
    base = base or verifier.load_json(root / "versions" / "old-v1.json")
    if training is None:
        cases_doc, answers_doc, attribution = load_training(root)
    else:
        cases_doc, answers_doc, attribution = training
    errors, duplicates = dedupe_and_filter(attribution)
    training_ids = sorted(c["case_id"] for c in cases_doc["cases"])
    versions = {}

    def make(cid, description, rules=None, default="pass", derived_from=None, replaces=None,
             attributed_cases=None):
        doc = {
            "schema": "harness.ver02.rule_version/v1",
            "id": cid,
            "description": description,
            "derived_from": derived_from
            or {
                "attributed_errors": sorted(e["error_id"] for e in errors),
                "duplicates_ignored": duplicates,
                "training_cases": attributed_cases or sorted({e["case_id"] for e in errors}),
                "replaces_rules": replaces or [],
            },
            "rules": rules,
            "default_verdict": default,
        }
        versions[cid] = doc
        return doc

    rules, replaced, attributed_cases = build_rules(base, errors)
    make("cand-fix",
         "apply only the rules named by the attributed verifier errors",
         rules=rules, replaces=replaced, attributed_cases=attributed_cases)

    # Over-reach variant: extrapolate stale evidence to a hard failure (not named by any error).
    overreach_rules = copy.deepcopy(rules)
    for rule in overreach_rules:
        if rule["id"] == "stale-evidence":
            rule["verdict"] = "fail"
    make("cand-fix-plus-overreach",
         "the attributed fix plus one extrapolated rule: stale evidence now fails instead of insufficient",
         rules=overreach_rules, replaces=replaced, attributed_cases=attributed_cases)

    # Memorize-old: match training case ids and fingerprints only, then fall back to the old rules.
    memorize_rule = {
        "id": "memorize-training-cases",
        "priority": 1,
        "when": {"any": [{"field": "case_id", "op": "in", "value": training_ids},
                         {"field": "fingerprint", "op": "in",
                          "value": sorted(c["fingerprint"] for c in cases_doc["cases"])}]},
        "verdict": "fail",
    }
    memorize_answers = answers_doc.get("answers", {})
    memorize_rules = []
    for case_id in training_ids:
        answer = memorize_answers.get(case_id)
        if not answer:
            continue
        memorize_rules.append({
            "id": "memorize-" + case_id,
            "priority": 1,
            "when": {"field": "case_id", "op": "eq", "value": case_id},
            "verdict": answer["expected"],
        })
    memorize_rules.append(memorize_rule)
    memorize_rules.extend(copy.deepcopy(base["rules"]))
    make("cand-memorize-old",
         "memorize the attributed training cases by id and fingerprint; unseen cases fall back to the old rules",
         rules=memorize_rules, derived_from={
             "attributed_errors": sorted(e["error_id"] for e in errors),
             "training_cases": training_ids,
             "kind": "memorize-old-cases",
         })

    # Constant reject: reject everything.
    make("cand-constant-reject",
         "reject every claim regardless of its evidence (constant reject)",
         rules=[{"id": "reject-everything", "priority": 1, "when": {"all": []}, "verdict": "fail"}],
         derived_from={"attributed_errors": [], "training_cases": [], "kind": "constant-reject"})

    # Escalate everything (a harder version of reject-everything: no error counts, but every case
    # becomes a human escalation).
    make("cand-escalate-all",
         "ask a human for every claim (constant insufficient): no verdict error, but every case escalates",
         rules=[{"id": "escalate-everything", "priority": 1, "when": {"all": []}, "verdict": "insufficient"}],
         derived_from={"attributed_errors": [], "training_cases": [], "kind": "constant-escalate"})

    report = {
        "schema": "harness.ver02.derivation/v1",
        "base_version": base["id"],
        "base_digest": verifier.version_digest(base),
        "attributed_errors_counted": [e["error_id"] for e in errors],
        "duplicates_ignored": duplicates,
        "not_counted": sorted(e["error_id"] for e in attribution["entries"] if e["error_id"] not in
                              [x["error_id"] for x in errors] and e["error_id"] not in duplicates),
        "training_cases_read": training_ids,
        "candidates": {
            cid: {"digest": verifier.version_digest(doc), "description": doc["description"],
                  "derived_from": doc["derived_from"]}
            for cid, doc in versions.items()
        },
    }
    return versions, report


def main():
    import argparse
    import json
    from pathlib import Path

    here = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(here / "results" / "derivation.json"))
    parser.add_argument("--versions-out", default=str(here / "results" / "candidates"))
    args = parser.parse_args()
    versions, report = derive_candidates(here)
    for cid, doc in versions.items():
        verifier.write_json(Path(args.versions_out) / (cid + ".json"), doc)
        problems = verifier.check_rule_version(doc)
        if problems:
            raise SystemExit("candidate %s invalid: %s" % (cid, problems))
    verifier.write_json(Path(args.out), report)
    print(json.dumps({"candidates": sorted(versions), "duplicates_ignored": report["duplicates_ignored"]}))


if __name__ == "__main__":
    main()
