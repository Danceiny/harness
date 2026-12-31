"""REC-05 replay: every fixture through `schedule.decide()`, checked against the fixture's own
`expect`, and every scenario through a host that follows the plan.

  python3 -B replay.py                  # run everything and guard the baseline; writes nothing
  python3 -B replay.py --update SAMPLE  # record a fresh result for one named sample only
  python3 -B replay.py --list           # the fixtures and scenarios, and where their events come from

The replay baseline is every file under `fixtures/`, `scenarios/` and `results/` plus `policy.json`.
`results/baseline.json` lists each of them with its SHA-256. A normal replay compares the baseline's
paths and contents before and after the run: a file added, deleted, renamed or rewritten fails it,
naming the path. `--update SAMPLE` names one sample (a fixture's or a scenario's `name`, one per
flag) and rewrites only that sample's entry in `results/replay.json` and its digests in the manifest;
an unknown sample, a stale unselected sample or any other changed baseline file fails and nothing is
written. There is no flag that rewrites the whole baseline.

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

sys.dont_write_bytecode = True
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
RESULTS_REL = "results/replay.json"
MANIFEST = os.path.join(HERE, "results", "baseline.json")
MANIFEST_REL = "results/baseline.json"
MANIFEST_SCHEMA = "harness.rec05.baseline/v1"
# The replay baseline: the committed inputs, expectations and recorded output. Everything under
# these directories is the baseline, whatever its name or suffix, not only the `.json` files the
# run reads. The manifest lists itself nowhere: it is the reference the others are checked against.
BASELINE_DIRS = ("fixtures", "scenarios", "results")
BASELINE_FILES = ("policy.json",)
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


def _sha256(data):
    return hashlib.sha256(data).hexdigest()


def baseline_bytes():
    """Every file of the replay baseline, as `relpath -> bytes`, sorted by path. The manifest
    `results/baseline.json` is the reference these are held against and is not one of them."""
    found = {}
    for name in BASELINE_FILES:
        path = os.path.join(HERE, name)
        if os.path.isfile(path):
            with open(path, "rb") as handle:
                found[name] = handle.read()
    for directory in BASELINE_DIRS:
        base = os.path.join(HERE, directory)
        if not os.path.isdir(base):
            continue
        for root, dirs, names in os.walk(base):
            dirs.sort()
            for name in sorted(names):
                path = os.path.join(root, name)
                if not os.path.isfile(path):
                    continue
                rel = os.path.relpath(path, HERE).replace(os.sep, "/")
                if rel == MANIFEST_REL:
                    continue
                with open(path, "rb") as handle:
                    found[rel] = handle.read()
    return dict(sorted(found.items()))


def digest_map(files):
    return {rel: _sha256(data) for rel, data in files.items()}


def manifest_text(files):
    document = {"schema": MANIFEST_SCHEMA, "files": digest_map(files)}
    return schedule.dump(document) + "\n"


def load_manifest():
    try:
        with open(MANIFEST, "r", encoding="utf-8") as handle:
            document = json.load(handle)
    except (OSError, ValueError) as error:
        raise RuntimeError(
            "results/baseline.json is missing or unreadable (%s); the replay cannot guard its baseline"
            % error)
    files = document.get("files") if isinstance(document, dict) else None
    if document.get("schema") != MANIFEST_SCHEMA or not isinstance(files, dict):
        raise RuntimeError("results/baseline.json is not a %s manifest" % MANIFEST_SCHEMA)
    return files


def baseline_problems(recorded, actual):
    """How `actual` (`relpath -> sha256`) differs from `recorded` (`relpath -> sha256`), one line
    per path: `added: …`, `deleted: …`, `changed: …`."""
    problems = []
    for rel in sorted(set(recorded) | set(actual)):
        if rel not in recorded:
            problems.append("added: %s" % rel)
        elif rel not in actual:
            problems.append("deleted: %s" % rel)
        elif recorded[rel] != actual[rel]:
            problems.append("changed: %s" % rel)
    return problems


def sample_owner(rel, directory):
    """The sample a baseline path belongs to, or None if it is not a fixture or scenario file."""
    path = os.path.join(HERE, rel)
    if directory == "fixtures" and rel.startswith("fixtures/"):
        loader = load_fixture
    elif directory == "scenarios" and rel.startswith("scenarios/"):
        loader = load_scenario
    else:
        return None
    if not os.path.isfile(path):
        return None
    try:
        return loader(path)["name"]
    except (OSError, ValueError, KeyError):
        return None


def results_entries(results):
    return {
        "fixtures": {entry["name"]: entry for entry in results.get("fixtures", [])},
        "scenarios": {entry["name"]: entry for entry in results.get("scenarios", [])},
    }


def stale_other_samples(recorded, fresh, selected):
    """The other samples whose recorded result is not what this run gives. `selected` is exempt:
    its entry is the one an update is allowed to change."""
    problems = []
    recorded_entries = results_entries(recorded)
    fresh_entries = results_entries(fresh)
    for group in ("fixtures", "scenarios"):
        for name in sorted(set(recorded_entries[group]) | set(fresh_entries[group])):
            if name == selected:
                continue
            if recorded_entries[group].get(name) != fresh_entries[group].get(name):
                problems.append("results/replay.json holds a stale result for another sample: %s" % name)
    # Everything outside the sample lists and the summary (which follows them) must already be
    # what this run gives: schema, policy, policy_digest.
    for key in sorted((set(recorded) | set(fresh)) - {"fixtures", "scenarios", "summary"}):
        if recorded.get(key) != fresh.get(key):
            problems.append("results/replay.json has a stale %s" % key)
    for group in ("fixtures", "scenarios"):
        if len(recorded.get(group, [])) != len(fresh.get(group, [])):
            problems.append("results/replay.json holds a different number of %s" % group)
    return problems


def update_problems(selected, recorded_files, before_files, fresh_text, runs):
    """What stands in the way of updating only `selected`: every baseline path whose change is not
    the selected sample's own, a selected sample that is unknown or has problems, and a recorded
    result of any other sample that this run no longer gives."""
    problems = []
    known = set()
    for path in _paths(FIXTURES):
        known.add(load_fixture(path)["name"])
    for path in _paths(SCENARIOS):
        known.add(load_scenario(path)["name"])
    if selected not in known:
        return ["unknown sample: %s" % selected], [], []
    recorded_digests = digest_map(before_files)
    selected_files = set()
    for rel in sorted(recorded_digests):
        if rel == RESULTS_REL:
            continue
        if (rel.startswith("fixtures/") and sample_owner(rel, "fixtures") == selected) or \
                (rel.startswith("scenarios/") and sample_owner(rel, "scenarios") == selected):
            selected_files.add(rel)
    for rel in sorted(set(recorded_files) | set(recorded_digests)):
        if rel not in recorded_files:
            problems.append("added: %s" % rel)
        elif rel not in recorded_digests:
            problems.append("deleted: %s" % rel)
        elif recorded_files[rel] != recorded_digests[rel] and rel not in selected_files and rel != RESULTS_REL:
            problems.append("changed outside the selected sample %s: %s" % (selected, rel))
    fresh = json.loads(fresh_text)
    try:
        with open(RESULTS, "r", encoding="utf-8") as handle:
            recorded = json.load(handle)
    except (OSError, ValueError) as error:
        return problems + ["results/replay.json is missing or unreadable: %s" % error], selected_files, []
    problems.extend(stale_other_samples(recorded, fresh, selected))
    for entry in runs["fixtures"] + runs["scenarios"]:
        if entry["name"] == selected and entry["problems"]:
            problems.append("the selected sample %s has expectation problems: %s"
                            % (selected, "; ".join(entry["problems"])))
    if problems:
        return problems, selected_files, []
    return [], selected_files, fresh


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


def fail_baseline(reason, problems):
    print("rec05-replay-failed reason=%s" % reason, file=sys.stderr)
    for problem in problems:
        print("  %s" % problem, file=sys.stderr)
    return 1


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description=__doc__.splitlines()[0])
    parser.add_argument("--update", action="append", default=[], metavar="SAMPLE",
                        help="record a fresh result for one named sample only (repeat is refused)")
    parser.add_argument("--list", action="store_true", help="list what is replayed and where it comes from")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    if len(args.update) > 1:
        return fail_baseline("input", ["one sample per --update run; got: %s" % ", ".join(args.update)])
    selected = args.update[0] if args.update else None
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
        recorded_files = load_manifest()
    except (ValueError, OSError, RuntimeError) as error:
        return fail_baseline("input", [str(error)])
    before_files = baseline_bytes()
    if selected is None:
        problems = baseline_problems(recorded_files, digest_map(before_files))
        if problems:
            return fail_baseline("baseline", problems)
    try:
        runs = run()
    except (ValueError, OSError, RuntimeError) as error:
        return fail_baseline("input", [str(error)])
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
    if selected is None:
        after_files = baseline_bytes()
        problems = baseline_problems(digest_map(before_files), digest_map(after_files))
        problems += [p for p in baseline_problems(recorded_files, digest_map(after_files))
                     if p not in problems]
        if problems:
            return fail_baseline("baseline", problems)
        try:
            with open(RESULTS, "r", encoding="utf-8") as handle:
                recorded = handle.read()
        except OSError as error:
            return fail_baseline("results", ["%s (run `python3 -B replay.py --update <sample>` "
                                             "for the named sample)" % error])
        if recorded != text:
            return fail_baseline("stale", [
                "results/replay.json is not what this run gives "
                "(run `--update <sample>` for the named sample and read the diff)",
                "results/replay.json",
            ])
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
    # Explicit update: only the named sample's result is rewritten, and only when its expectation
    # holds and no other baseline path changed.
    problems, selected_files, fresh = update_problems(selected, recorded_files, before_files, text, runs)
    if problems:
        return fail_baseline("update", problems)
    if failed:
        return fail_baseline("expect", ["the selected sample %s has expectation problems" % selected])
    changed = set(selected_files) | {RESULTS_REL, MANIFEST_REL}
    with open(RESULTS, "w", encoding="utf-8") as handle:
        handle.write(text)
    with open(MANIFEST, "w", encoding="utf-8") as handle:
        handle.write(manifest_text(baseline_bytes()))
    after_files = baseline_bytes()
    touched = baseline_problems(digest_map(before_files), digest_map(after_files))
    outside = [p for p in touched if p.split(": ", 1)[-1] not in changed]
    if outside:
        return fail_baseline("update", outside)
    after = baseline_problems(load_manifest(), digest_map(after_files))
    if after:
        return fail_baseline("baseline", after)
    for rel in sorted(changed):
        print("ok - updated %s" % rel)
    totals = results_of(runs)["summary"]
    print("rec05-update-ok sample=%s files=%d fixtures=%d/%d steps=%d scenarios=%d/%d events=%d "
          "accepted=%d rejected=%d units=%d merged=%d" % (
              selected, len(changed), totals["fixtures"], totals["fixtures"], totals["steps"],
              totals["scenarios"], totals["scenarios"], totals["events"], totals["accepted"],
              totals["rejected"], totals["units"], totals["merged"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
