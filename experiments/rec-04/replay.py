"""REC-04 replay: every fixture through `blocks.decide()`, checked against the fixture's own `expect`.

  python3 -B replay.py           # run every fixture; fail when results/replay.json is not what this run gives
  python3 -B replay.py --write   # write results/replay.json from this run
  python3 -B replay.py --list    # the fixtures and where their events come from

Each fixture is a JSON object: `name`, `provenance` (where its events come from), `events` (the
ordered stream), `expect` (what the report must say) and, when the deadline passes after the last
event, `now` (the fixed clock the report is dated by). `expect` is written by hand from the rules,
not copied from a run: the runner compares it with the report field by field, and a list or an
object there is compared in full, while keys of an object that `expect` leaves out are not looked
at. The last line is `rec04-replay-ok ...`; the exit code is 1 when any fixture fails.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import blocks  # noqa: E402

FIXTURES = os.path.join(HERE, "fixtures")
RESULTS = os.path.join(HERE, "results", "replay.json")
RESULTS_SCHEMA = "harness.rec04.replay/v1"
TOP_LEVEL = (
    "counts", "gaps", "actions", "open", "rejected", "suppressed", "revoked", "defects", "materials",
)


def load_fixture(path):
    with open(path, "r", encoding="utf-8") as handle:
        fixture = json.load(handle)
    if not isinstance(fixture, dict) or not isinstance(fixture.get("events"), list):
        raise ValueError("%s: a fixture is an object with an `events` list" % path)
    for field in ("name", "provenance", "expect"):
        if field not in fixture:
            raise ValueError("%s: a fixture needs `%s`" % (path, field))
    return fixture


def fixture_paths():
    return [
        os.path.join(FIXTURES, name)
        for name in sorted(os.listdir(FIXTURES))
        if name.endswith(".json")
    ]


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


def provenance_problems(fixture, report):
    """Every event says where it comes from, and the fixture's own word for it holds."""
    problems = []
    origins = report["origins"]
    if "unspecified" in origins:
        problems.append("%d events carry no origin" % origins["unspecified"])
    kind = fixture["provenance"].get("kind")
    if kind == "synthetic" and set(origins) != {"synthetic"}:
        problems.append("a synthetic fixture holds events of origin %s" % sorted(origins))
    elif kind == "real" and "real" not in origins:
        problems.append("a real fixture holds no real event")
    elif kind not in ("synthetic", "real"):
        problems.append("provenance.kind must be synthetic or real: %r" % (kind,))
    return problems


def check(fixture, report):
    expect = fixture["expect"]
    problems = provenance_problems(fixture, report)
    for field in TOP_LEVEL:
        if field in expect:
            problems.extend(compare(expect[field], report[field], field))
    if "tasks" in expect:
        by_id = {task["task"]: task for task in report["tasks"]}
        for task_id, wanted in expect["tasks"].items():
            if task_id not in by_id:
                problems.append("tasks.%s: no such task in the report" % task_id)
            else:
                problems.extend(compare(wanted, by_id[task_id], "tasks.%s" % task_id))
        extra = sorted(set(by_id) - set(expect["tasks"]))
        if extra:
            problems.append("tasks: the report also holds %s" % extra)
    return problems


def run():
    """Every fixture, its report, and what is wrong with it."""
    runs = []
    for path in fixture_paths():
        fixture = load_fixture(path)
        report = blocks.decide(fixture["events"], now=fixture.get("now"))
        runs.append({
            "name": fixture["name"],
            "provenance": fixture["provenance"],
            "report": report,
            "problems": check(fixture, report),
        })
    return runs


def results_of(runs):
    totals = {"fixtures": len(runs), "events": 0, "accepted": 0, "rejected": 0, "actions": 0,
              "revoked": 0, "open": 0, "suppressed": 0, "defects": 0}
    for run in runs:
        report = run["report"]
        totals["events"] += report["counts"]["events"]
        totals["accepted"] += report["counts"]["accepted"]
        totals["rejected"] += report["counts"]["rejected"]
        totals["actions"] += len(report["actions"])
        totals["revoked"] += len(report["revoked"])
        totals["open"] += len(report["open"])
        totals["suppressed"] += len(report["suppressed"])
        totals["defects"] += len(report["defects"])
    return {
        "schema": RESULTS_SCHEMA,
        "implementation": blocks.IMPLEMENTATION,
        "fixtures": [
            {
                "name": run["name"],
                "provenance": run["provenance"],
                "report": run["report"],
            }
            for run in runs
        ],
        "summary": totals,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description=__doc__.splitlines()[0])
    parser.add_argument("--write", action="store_true", help="write results/replay.json from this run")
    parser.add_argument("--list", action="store_true", help="list the fixtures and their provenance")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    try:
        if args.list:
            for path in fixture_paths():
                fixture = load_fixture(path)
                print("%-34s %-9s %3d events · %s" % (
                    fixture["name"], fixture["provenance"]["kind"], len(fixture["events"]),
                    fixture["provenance"]["note"],
                ))
            return 0
        runs = run()
    except (ValueError, OSError) as error:
        print("rec04-replay-failed reason=fixture: %s" % error, file=sys.stderr)
        return 1
    failed = 0
    for entry in runs:
        report = entry["report"]
        if entry["problems"]:
            failed += 1
            print("not ok - %s" % entry["name"])
            for problem in entry["problems"]:
                print("    %s" % problem)
        else:
            print("ok - %s: events %d, rejected %d, actions %d, open %d, suppressed %d" % (
                entry["name"], report["counts"]["events"], report["counts"]["rejected"],
                len(report["actions"]), len(report["open"]), len(report["suppressed"]),
            ))
    text = blocks.dump(results_of(runs)) + "\n"
    if args.write:
        os.makedirs(os.path.dirname(RESULTS), exist_ok=True)
        with open(RESULTS, "w", encoding="utf-8") as handle:
            handle.write(text)
    else:
        try:
            with open(RESULTS, "r", encoding="utf-8") as handle:
                recorded = handle.read()
        except OSError as error:
            print("rec04-replay-failed reason=results: %s (run with --write)" % error, file=sys.stderr)
            return 1
        if recorded != text:
            print("rec04-replay-failed reason=stale: results/replay.json is not what this run gives "
                  "(run with --write and read the diff)", file=sys.stderr)
            return 1
    if failed:
        print("rec04-replay-failed reason=expect fixtures=%d/%d" % (len(runs) - failed, len(runs)),
              file=sys.stderr)
        return 1
    totals = results_of(runs)["summary"]
    print("rec04-replay-ok fixtures=%d/%d events=%d accepted=%d rejected=%d actions=%d revoked=%d "
          "open=%d suppressed=%d defects=%d"
          % (len(runs), len(runs), totals["events"], totals["accepted"], totals["rejected"],
             totals["actions"], totals["revoked"], totals["open"], totals["suppressed"],
             totals["defects"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
