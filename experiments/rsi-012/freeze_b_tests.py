#!/usr/bin/env python3
"""Freeze B's tests BEFORE the RSI-012 comparison runs (issue #32).

B's synthetic cases (`cases/b-cases.json`), the verifier's holdout spec (`holdout/holdout.json`)
and the decision rule are frozen into `freeze/FREEZE.json` with a UTC timestamp and SHA-256
digests. The pilot refuses to compare unless the freeze file exists, its digests match the files
on disk, and the freeze time is not later than the comparison start time.

    python3 experiments/rsi-012/freeze_b_tests.py            # write freeze/FREEZE.json (once)
    python3 experiments/rsi-012/freeze_b_tests.py --check    # verify the freeze; exit 1 if broken
"""
import argparse
import datetime
import hashlib
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
FREEZE = HERE / "freeze" / "FREEZE.json"

DECISION_RULE = {
    "id": "rsi012-keep-a-local-unless-b-benefits",
    "text": "Keep the A-local version unless the general mechanism + local configuration reduces B's missed reviews without increasing B's false blocks.",
    "keep_a_local_if": [
        "B missed reviews under the general arm >= B missed reviews under the original arm (no benefit)",
        "OR B false blocks under the general arm > B false blocks under the original arm (false blocks increase)",
    ],
    "rollout_general_if": "B missed reviews decrease and B false blocks do not increase",
    "on_keep_a_local": "withdraw the shared candidate from the pool and revert B's local configuration",
}


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def frozen_fields():
    return {
        "schema": "harness.rsi012.freeze/v1",
        "experiment": "RSI-012",
        "issue": "Danceiny/harness#32",
        "roadmap": "Danceiny/harness#14",
        "b_tests": {
            "file": "experiments/rsi-012/cases/b-cases.json",
            "sha256": sha256(HERE / "cases" / "b-cases.json"),
            "cases": len(json.loads((HERE / "cases" / "b-cases.json").read_text(encoding="utf-8"))["cases"]),
        },
        "a_cases": {
            "file": "experiments/rsi-012/cases/a-cases.json",
            "sha256": sha256(HERE / "cases" / "a-cases.json"),
            "cases": len(json.loads((HERE / "cases" / "a-cases.json").read_text(encoding="utf-8"))["cases"]),
        },
        "holdout": {
            "file": "experiments/rsi-012/holdout/holdout.json",
            "sha256": sha256(HERE / "holdout" / "holdout.json"),
        },
        "arms": [
            {"id": "original", "what": "no approval check (the behaviour before any correction)"},
            {"id": "a_only", "what": "A's own regression test (experiments/org-03 review-check.sh): hardcoded releases/ + reviews/ + release/reviewer/decision; A-local, not given to B"},
            {"id": "general", "what": "the shared approval-gap check + each organization's local policy file (A: requires approval; B: requires_approval false)"},
        ],
        "decision_rule": DECISION_RULE,
        "market_validation": {"todo": True, "note": "two simulated organizations are not market validation"},
    }


def write_freeze(force=False):
    if FREEZE.exists() and not force:
        print("freeze already exists at %s; refusing to overwrite (a freeze is written once, before the comparison)" % FREEZE)
        return 1
    fields = frozen_fields()
    fields["frozen_at"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    fields["frozen_at_note"] = (
        "Written before the first RSI-012 comparison run; the pilot writes started_at to results/report.json "
        "and refuses to run unless started_at >= frozen_at. Any edit to b-cases.json or holdout.json after this "
        "point is detected by --check and by the pilot."
    )
    FREEZE.parent.mkdir(parents=True, exist_ok=True)
    FREEZE.write_text(json.dumps(fields, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print("frozen %s at %s (b-cases %s, holdout %s)" % (
        FREEZE, fields["frozen_at"], fields["b_tests"]["sha256"][:12], fields["holdout"]["sha256"][:12]))
    return 0


def check_freeze(started_at=None):
    """Problems with the freeze (empty: sound). `started_at` also requires frozen_at <= started_at."""
    problems = []
    if not FREEZE.is_file():
        return ["freeze/FREEZE.json is missing: run freeze_b_tests.py before the comparison"]
    try:
        doc = json.loads(FREEZE.read_text(encoding="utf-8"))
    except ValueError as exc:
        return ["freeze/FREEZE.json is not JSON: %s" % exc]
    current = frozen_fields()
    if doc.get("schema") != current["schema"]:
        problems.append("freeze schema is %r" % doc.get("schema"))
    for key in ("b_tests", "a_cases", "holdout"):
        if doc.get(key, {}).get("sha256") != current[key]["sha256"]:
            problems.append("%s sha256 changed since the freeze (frozen %r, now %r)" % (
                key, doc.get(key, {}).get("sha256"), current[key]["sha256"]))
    if doc.get("decision_rule") != DECISION_RULE:
        problems.append("decision rule changed since the freeze")
    frozen_at = doc.get("frozen_at", "")
    if not frozen_at:
        problems.append("frozen_at is missing")
    elif started_at:
        def parse(text):
            return datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc)
        try:
            if parse(started_at) < parse(frozen_at):
                problems.append("comparison started_at %s is earlier than frozen_at %s" % (started_at, frozen_at))
        except ValueError:
            problems.append("cannot compare timestamps %r and %r" % (started_at, frozen_at))
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify the freeze instead of writing it")
    parser.add_argument("--force", action="store_true", help="overwrite an existing freeze (never used for a recorded run)")
    parser.add_argument("--started-at", default="", help="with --check: the comparison start time to compare with frozen_at")
    args = parser.parse_args(argv)
    if args.check:
        problems = check_freeze(args.started_at or None)
        for problem in problems:
            print("freeze broken: %s" % problem)
        if not problems:
            print("freeze ok")
        return 0 if not problems else 1
    return write_freeze(force=args.force)


if __name__ == "__main__":
    sys.exit(main())
