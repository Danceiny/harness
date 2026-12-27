"""REC-05 replay: every fixture through `schedule.decide()`, checked against the fixture's own
`expect`, and every scenario through a host that follows the plan.

  python3 -B replay.py           # run everything; fail when results/replay.json is not what this run gives
  python3 -B replay.py --write   # write results/replay.json from this run
  python3 -B replay.py --list    # the fixtures and scenarios, and where their events come from

A fixture is a JSON object: `name`, `provenance` (where its events come from), `events` (the
ordered stream), optional `policy` and `now`, optional `steps` (what the plan must say after the
first N events) and `expect` (what the final plan must say). `expect` is written by hand from the
rules, not copied from a run: the runner compares it with the report field by field, and a list or
an object there is compared in full, while keys of an object that `expect` leaves out are not
looked at.

A scenario is a `world` (requests, facts, harm, withdrawals) that `follow.py` runs: the host
starts what the plan dispatches and reports `done` after each unit's `duration`. Its `expect`
pins what the rules say must come out — the order of the starts, how many units overtook another
and after whose promotion — and two invariants hold whatever it says: the plan never exceeds the
concurrency limit, and no unit is overtaken once it has been promoted.

The last line is `rec05-replay-ok ...`; the exit code is 1 when any fixture or scenario fails.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import follow  # noqa: E402
import schedule  # noqa: E402

FIXTURES = os.path.join(HERE, "fixtures")
SCENARIOS = os.path.join(HERE, "scenarios")
POLICY_FILE = os.path.join(HERE, "policy.json")
RESULTS = os.path.join(HERE, "results", "replay.json")
RESULTS_SCHEMA = "harness.rec05.replay/v1"
TOP_LEVEL = (
    "as_of", "policy", "withheld", "counts", "dispatch", "deferred", "running", "over_limit",
    "merges", "duplicates", "rejected", "gaps",
)


def _paths(directory):
    return [
        os.path.join(directory, name)
        for name in sorted(os.listdir(directory))
        if name.endswith(".json")
    ]


def load_fixture(path):
    with open(path, "r", encoding="utf-8") as handle:
        fixture = json.load(handle)
    if not isinstance(fixture, dict) or not isinstance(fixture.get("events"), list):
        raise ValueError("%s: a fixture is an object with an `events` list" % path)
    for field in ("name", "provenance", "expect"):
        if field not in fixture:
            raise ValueError("%s: a fixture needs `%s`" % (path, field))
    return fixture


def load_scenario(path):
    with open(path, "r", encoding="utf-8") as handle:
        scenario = json.load(handle)
    if not isinstance(scenario, dict) or not isinstance(scenario.get("world"), list):
        raise ValueError("%s: a scenario is an object with a `world` list" % path)
    for field in ("name", "provenance", "expect"):
        if field not in scenario:
            raise ValueError("%s: a scenario needs `%s`" % (path, field))
    return scenario


def compare(expected, actual, path):
    """What differs between what a fixture expects and what the report says, at `path`."""
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            return ["%s: expected an object, got %r" % (path, actual)]
        problems = []
        for key, value in expected.items():
            if key not in actual:
                problems.append("%s.%s: missing from the report" % (path, key))
            else:
                problems.extend(compare(value, actual[key], "%s.%s" % (path, key)))
        return problems
    if isinstance(expected, list):
        if not isinstance(actual, list) or len(actual) != len(expected):
            return ["%s: expected %d items, got %r" % (path, len(expected), actual)]
        problems = []
        for index, pair in enumerate(zip(expected, actual)):
            problems.extend(compare(pair[0], pair[1], "%s[%d]" % (path, index)))
        return problems
    if expected != actual:
        return ["%s: expected %r, got %r" % (path, expected, actual)]
    return []


def provenance_problems(provenance, origins):
    """Every event says where it comes from, and the fixture's own word for it holds."""
    problems = []
    if "unspecified" in origins:
        problems.append("%d events carry no origin" % origins["unspecified"])
    kind = provenance.get("kind")
    if kind == "synthetic" and set(origins) != {"synthetic"}:
        problems.append("a synthetic fixture holds events of origin %s" % sorted(origins))
    elif kind == "real" and "real" not in origins:
        problems.append("a real fixture holds no real event")
    elif kind not in ("synthetic", "real"):
        problems.append("provenance.kind must be synthetic or real: %r" % (kind,))
    return problems


def check(expect, report, provenance, whole=True):
    """What the report says that `expect` does not. `whole` is for the final plan: every unit
    must be named there, while a step may name the units it is about."""
    problems = provenance_problems(provenance, report["origins"])
    for field in TOP_LEVEL:
        if field in expect:
            problems.extend(compare(expect[field], report[field], field))
    if "audit" in expect:
        by_seq = {str(entry["seq"]): entry for entry in report["audit"]}
        for seq, wanted in expect["audit"].items():
            if seq not in by_seq:
                problems.append("audit.%s: no such event in the report" % seq)
            else:
                problems.extend(compare(wanted, by_seq[seq], "audit.%s" % seq))
    if "units" in expect:
        by_key = {unit["key"]: unit for unit in report["units"]}
        for key, wanted in expect["units"].items():
            if key not in by_key:
                problems.append("units.%s: no such unit in the report" % key)
            else:
                problems.extend(compare(wanted, by_key[key], "units.%s" % key))
        extra = sorted(set(by_key) - set(expect["units"]))
        if whole and extra:
            problems.append("units: the report also holds %s" % extra)
    return problems


def run_fixture(fixture):
    events, policy = fixture["events"], fixture.get("policy")
    report = schedule.decide(events, now=fixture.get("now"), policy=policy)
    problems = check(fixture["expect"], report, fixture["provenance"])
    steps = []
    for step in fixture.get("steps", []):
        after = step["after"]
        if not isinstance(after, int) or not 1 <= after <= len(events):
            raise ValueError("%s: a step is `after` 1..%d events, not %r"
                             % (fixture["name"], len(events), after))
        at_step = schedule.decide(events[:after], policy=policy)
        step_problems = check(step["expect"], at_step, fixture["provenance"], whole=False)
        steps.append({"after": after, "as_of": at_step["as_of"], "problems": step_problems})
        problems.extend("after %d events: %s" % (after, problem) for problem in step_problems)
    return {"name": fixture["name"], "provenance": fixture["provenance"], "report": report,
            "steps": steps, "problems": problems}


def run_scenario(scenario):
    run = follow.follow(scenario["world"], policy=scenario.get("policy"),
                        duration=scenario.get("duration", 1800))
    starts = [row for row in run["timeline"] if row["event"] == "start"]
    jumps = follow.overtaking(run["report"])
    first = {}
    for row in starts:
        first.setdefault(row["key"], row["at"])
    summary = {
        "violations": len(run["violations"]),
        "overtakes": len(jumps),
        "after_promotion": sum(1 for jump in jumps if jump["after_promotion"]),
        "starts": len(starts),
        "order": [row["key"] for row in starts],
        "first_started_at": first,
    }
    problems = []
    expect = scenario["expect"]
    for field in ("violations", "overtakes", "after_promotion", "starts", "order"):
        if field in expect:
            problems.extend(compare(expect[field], summary[field], field))
    if "first_started_at" in expect:
        for key, at in expect["first_started_at"].items():
            if first.get(key) != at:
                problems.append("first_started_at.%s: expected %r, got %r" % (key, at, first.get(key)))
    # Two invariants hold whatever the scenario says.
    for violation in run["violations"]:
        problems.append("the plan exceeded the limit at %s: %d dispatching, %d running"
                        % (violation["at"], violation["dispatch"], violation["running"]))
    for jump in jumps:
        if jump["after_promotion"]:
            problems.append("%s overtook %s after it was promoted (%s waited since %s, %s since %s)"
                            % (jump["ahead"], jump["behind"], jump["ahead"],
                               jump["ahead_ready_since"], jump["behind"], jump["behind_ready_since"]))
    if run["report"]["withheld"]:
        problems.append("the plan was withheld: %s" % run["report"]["gaps"])
    return {
        "name": scenario["name"], "provenance": scenario["provenance"],
        "policy": run["report"]["policy"], "duration": scenario.get("duration", 1800),
        "summary": summary, "problems": problems,
        "record": {
            "starts": [{field: row[field] for field in
                        ("at", "seq", "key", "ready_since", "damage", "lane", "waiting", "attempt")}
                       for row in starts],
        },
    }


def run():
    """Every fixture and scenario, its report, and what is wrong with it."""
    return {
        "fixtures": [run_fixture(load_fixture(path)) for path in _paths(FIXTURES)],
        "scenarios": [run_scenario(load_scenario(path)) for path in _paths(SCENARIOS)],
    }


def policy_digest():
    with open(POLICY_FILE, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


def results_of(runs):
    fixtures, scenarios = runs["fixtures"], runs["scenarios"]
    totals = {"fixtures": len(fixtures), "scenarios": len(scenarios), "steps": 0, "events": 0,
              "accepted": 0, "rejected": 0, "units": 0, "merged": 0}
    for entry in fixtures:
        report = entry["report"]
        totals["steps"] += len(entry["steps"])
        totals["events"] += report["counts"]["events"]
        totals["accepted"] += report["counts"]["accepted"]
        totals["rejected"] += report["counts"]["rejected"]
        totals["units"] += report["counts"]["units"]
        totals["merged"] += report["counts"]["merged"]
    return {
        "schema": RESULTS_SCHEMA,
        "policy": schedule.POLICY,
        "policy_digest": policy_digest(),
        "fixtures": [
            {
                "name": entry["name"],
                "provenance": entry["provenance"],
                "policy": entry["report"]["policy"],
                "steps": [{"after": step["after"], "as_of": step["as_of"]} for step in entry["steps"]],
                "report": entry["report"],
            }
            for entry in fixtures
        ],
        "scenarios": [
            {
                "name": entry["name"],
                "provenance": entry["provenance"],
                "policy": entry["policy"],
                "duration": entry["duration"],
                "summary": entry["summary"],
                "record": entry["record"],
            }
            for entry in scenarios
        ],
        "summary": totals,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description=__doc__.splitlines()[0])
    parser.add_argument("--write", action="store_true", help="write results/replay.json from this run")
    parser.add_argument("--list", action="store_true", help="list what is replayed and where it comes from")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    try:
        if args.list:
            for path in _paths(FIXTURES):
                fixture = load_fixture(path)
                print("%-32s %-9s %3d events · %s" % (
                    fixture["name"], fixture["provenance"]["kind"], len(fixture["events"]),
                    fixture["provenance"]["note"],
                ))
            for path in _paths(SCENARIOS):
                scenario = load_scenario(path)
                print("%-32s %-9s %3d world events · %s" % (
                    scenario["name"], scenario["provenance"]["kind"], len(scenario["world"]),
                    scenario["provenance"]["note"],
                ))
            return 0
        runs = run()
    except (ValueError, OSError, RuntimeError) as error:
        print("rec05-replay-failed reason=input: %s" % error, file=sys.stderr)
        return 1
    failed = 0
    steps = 0
    for entry in runs["fixtures"]:
        report = entry["report"]
        steps += len(entry["steps"])
        if entry["problems"]:
            failed += 1
            print("not ok - %s" % entry["name"])
            for problem in entry["problems"]:
                print("    %s" % problem)
        else:
            print("ok - %s: events %d, rejected %d, units %d, merged %d, dispatch %d, deferred %d%s"
                  % (entry["name"], report["counts"]["events"], report["counts"]["rejected"],
                     report["counts"]["units"], report["counts"]["merged"],
                     report["counts"]["dispatch"], report["counts"]["deferred"],
                     " (withheld)" if report["withheld"] else ""))
    for entry in runs["scenarios"]:
        summary = entry["summary"]
        if entry["problems"]:
            failed += 1
            print("not ok - %s" % entry["name"])
            for problem in entry["problems"]:
                print("    %s" % problem)
        else:
            print("ok - %s: starts %d, overtakes %d, after promotion %d, limit violations %d"
                  % (entry["name"], summary["starts"], summary["overtakes"],
                     summary["after_promotion"], summary["violations"]))
    text = schedule.dump(results_of(runs)) + "\n"
    if args.write:
        os.makedirs(os.path.dirname(RESULTS), exist_ok=True)
        with open(RESULTS, "w", encoding="utf-8") as handle:
            handle.write(text)
    else:
        try:
            with open(RESULTS, "r", encoding="utf-8") as handle:
                recorded = handle.read()
        except OSError as error:
            print("rec05-replay-failed reason=results: %s (run with --write)" % error, file=sys.stderr)
            return 1
        if recorded != text:
            print("rec05-replay-failed reason=stale: results/replay.json is not what this run gives "
                  "(run with --write and read the diff)", file=sys.stderr)
            return 1
    if failed:
        print("rec05-replay-failed reason=expect fixtures=%d/%d scenarios=%d/%d"
              % (len(runs["fixtures"]) - sum(1 for e in runs["fixtures"] if e["problems"]),
                 len(runs["fixtures"]),
                 len(runs["scenarios"]) - sum(1 for e in runs["scenarios"] if e["problems"]),
                 len(runs["scenarios"])), file=sys.stderr)
        return 1
    totals = results_of(runs)["summary"]
    print("rec05-replay-ok fixtures=%d/%d steps=%d scenarios=%d/%d events=%d accepted=%d rejected=%d "
          "units=%d merged=%d" % (totals["fixtures"], totals["fixtures"], totals["steps"],
                                  totals["scenarios"], totals["scenarios"], totals["events"],
                                  totals["accepted"], totals["rejected"], totals["units"],
                                  totals["merged"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
