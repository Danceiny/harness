#!/usr/bin/env python3
"""Freeze RSI-012 round 2's tests before the comparison (issue #32).

Writes freeze/FREEZE.json once: the sha256 of B's tests (round 1's cases/b-cases.json, which must
still be the bytes round 1 froze), A's cases, C's cases, the round-2 holdout spec and every holdout
check script, the arms and the decision rule, with the time of the freeze. `--check` verifies it:
any edit to a frozen file, a changed decision rule, or a comparison that started before the freeze
is reported. round2.py refuses to run while --check reports a problem.

    python3 experiments/rsi-012/round2/freeze_round2.py            # write (refuses to overwrite)
    python3 experiments/rsi-012/round2/freeze_round2.py --check    # verify
"""
import argparse
import datetime
import hashlib
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
RSI012 = HERE.parent
REPO = RSI012.parent.parent
FREEZE = HERE / "freeze" / "FREEZE.json"
ROUND1_FREEZE = RSI012 / "freeze" / "FREEZE.json"

ARMS = [
    {"id": "original", "what": "no approval check"},
    {"id": "a_only", "what": "A's ORG-03 regression test (releases/ + reviews/, one second seat), installed as-is"},
    {"id": "general_v1", "what": "round 1's shared approval-gap check (policy schema v1) + the organization's best v1 policy"},
    {"id": "general_v2", "what": "the round-2 approval-gap check (policy schema v2: several approvers, named approvers, roles) + the organization's policy"},
]

DECISION_RULE = {
    "id": "rsi012-round2-v2-before-wider-transfer",
    "text": "Treat policy schema v2 as verified for a wider transfer trial only if the independent verifier accepts it on "
            "the frozen round-2 holdout, rejects the sample-tuned v2, v2 reduces C's missed reviews against v1 without "
            "adding false blocks, and v2 leaves A's and B's missed reviews and false blocks where v1 had them. Otherwise "
            "keep schema v1.",
    "v2_verified_if": [
        "harness rsi reverify accepts cand_rsi012_approval_gap_v2 on holdout/holdout.json",
        "AND harness rsi reverify rejects the sample-tuned v2 (fixtures/tuned-approval-gap-v2.py)",
        "AND C missed reviews under general_v2 < C missed reviews under general_v1",
        "AND C false blocks under general_v2 <= C false blocks under general_v1",
        "AND for A and B: general_v2 missed reviews == general_v1 missed reviews and general_v2 false blocks == general_v1 false blocks",
    ],
    "on_verified": "v2 may be proposed for a wider transfer trial; sharing it still needs the pool owner's approval (round 1's share gate). Nothing is exported in round 2.",
    "otherwise": "keep schema v1; v2 stays a local experiment",
}


def rel(path):
    return pathlib.Path(path).resolve().relative_to(REPO).as_posix()


def sha256(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def case_file(path):
    return {"file": rel(path), "sha256": sha256(path),
            "cases": len(json.loads(pathlib.Path(path).read_text(encoding="utf-8"))["cases"])}


def frozen_fields():
    checks = sorted((HERE / "holdout" / "checks").glob("*.sh"))
    return {
        "schema": "harness.rsi012.freeze/v2",
        "experiment": "RSI-012 round 2",
        "issue": "Danceiny/harness#32",
        "roadmap": "Danceiny/harness#14",
        "b_tests": case_file(RSI012 / "cases" / "b-cases.json"),
        "a_cases": case_file(RSI012 / "cases" / "a-cases.json"),
        "c_cases": case_file(HERE / "cases" / "c-cases.json"),
        "holdout": {"file": rel(HERE / "holdout" / "holdout.json"), "sha256": sha256(HERE / "holdout" / "holdout.json"),
                    "checks": {p.name: sha256(p) for p in checks}},
        "arms": ARMS,
        "decision_rule": DECISION_RULE,
        "market_validation": {"todo": True, "note": "three simulated organizations are not market validation"},
    }


def round1_b_sha():
    return json.loads(ROUND1_FREEZE.read_text(encoding="utf-8"))["b_tests"]["sha256"]


def write_freeze(force=False):
    if FREEZE.exists() and not force:
        print("freeze already exists at %s; refusing to overwrite (a freeze is written once, before the comparison)" % FREEZE)
        return 1
    fields = frozen_fields()
    if fields["b_tests"]["sha256"] != round1_b_sha():
        print("B's tests differ from what round 1 froze: refusing to freeze", file=sys.stderr)
        return 1
    fields["frozen_at"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    fields["frozen_at_note"] = ("Written before the first round-2 comparison; round2.py records started_at and refuses to run "
                                "unless started_at >= frozen_at and every frozen sha256 still matches.")
    FREEZE.parent.mkdir(parents=True, exist_ok=True)
    FREEZE.write_text(json.dumps(fields, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print("frozen %s at %s (b %s, c %s, holdout %s)" % (rel(FREEZE), fields["frozen_at"], fields["b_tests"]["sha256"][:12],
                                                     fields["c_cases"]["sha256"][:12], fields["holdout"]["sha256"][:12]))
    return 0


def parse_time(text):
    return datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc)


def check_freeze(started_at=None, freeze_path=None):
    """Problems with the freeze (empty: sound). With `started_at`, also frozen_at <= started_at."""
    path = pathlib.Path(freeze_path) if freeze_path else FREEZE
    if not path.is_file():
        return ["round2/freeze/FREEZE.json is missing: run freeze_round2.py before the comparison"]
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        return ["round2/freeze/FREEZE.json is not JSON: %s" % exc]
    current = frozen_fields()
    problems = []
    if doc.get("schema") != current["schema"]:
        problems.append("freeze schema is %r" % doc.get("schema"))
    for key in ("b_tests", "a_cases", "c_cases"):
        if doc.get(key, {}).get("sha256") != current[key]["sha256"]:
            problems.append("%s changed since the freeze" % key)
    if doc.get("b_tests", {}).get("sha256") != round1_b_sha():
        problems.append("B's tests are not the ones round 1 froze")
    if doc.get("holdout", {}).get("sha256") != current["holdout"]["sha256"]:
        problems.append("holdout spec changed since the freeze")
    if doc.get("holdout", {}).get("checks") != current["holdout"]["checks"]:
        problems.append("holdout checks changed since the freeze")
    if doc.get("decision_rule") != DECISION_RULE:
        problems.append("decision rule changed since the freeze")
    if doc.get("arms") != ARMS:
        problems.append("arms changed since the freeze")
    frozen_at = doc.get("frozen_at", "")
    if not frozen_at:
        problems.append("frozen_at is missing")
    elif started_at:
        try:
            if parse_time(started_at) < parse_time(frozen_at):
                problems.append("comparison started_at %s is earlier than frozen_at %s" % (started_at, frozen_at))
        except ValueError:
            problems.append("cannot compare timestamps %r and %r" % (started_at, frozen_at))
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--check", action="store_true", help="verify the freeze instead of writing it")
    args = parser.parse_args(argv)
    if args.check:
        problems = check_freeze()
        for p in problems:
            print("freeze problem: %s" % p)
        if not problems:
            print("freeze ok: %s" % json.loads(FREEZE.read_text(encoding="utf-8"))["frozen_at"])
        return 1 if problems else 0
    return write_freeze()


if __name__ == "__main__":
    sys.exit(main())
