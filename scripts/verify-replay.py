#!/usr/bin/env python3
"""Pin and replay local changes without managing project checkouts.

  python3 scripts/verify-replay.py select . ../hotel-be ../hotel-be/hotel-fe > cases.json
  python3 scripts/verify-replay.py pair cases.json /path/to/driver warm results.jsonl
  python3 scripts/verify-replay.py report cases.json results.jsonl

For existing isolated fixtures use scripts/verify-replay-driver.py. See its
module documentation for the layout, environment and check markers.

The driver is a trusted, project-specific executable. It owns provisioning and
retiring isolated checkouts under project policy. Each invocation receives
one JSON request on stdin (sample, scenario, arm), a scratch HARNESS_HOME
shared across that arm's three calls, and the action as argv[1].

prepare: restore the exact source, diff base, dependencies and native cache
         snapshot. Seed reusable receipts for warm scenarios. Emit JSON
         {head, base, host, toolchain, cache_snapshot, command, entry}
         with entry "direct" or "harness". Reject dirty or mismatched inputs.
verify:  run the arm until acceptable evidence is available, including queue
         and remote waits. Persist evidence outside scratch. Emit JSON
         {evidence, checks, stages_ms, fallback, remote_hit}. checks maps
         every required check (including reuse) to "pass" or "fail".
         stages_ms maps executed stage names to milliseconds. fallback is
         null or a reason. remote_hit is boolean. Exit nonzero
         on failure. Keep raw logs out of stdout.
cleanup: release the arm, even on failure. No JSON response needed.

Run separately for warm, cold, new-worktree, cross-machine and invalidated.
Compare each entry and scenario separately. Statistics concern the recorded
pairs only. Independent coverage and audit evidence are still required.
"""
import argparse
import json
import math
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

PROJECTS = ("harness", "hotel-be", "hotel-fe")
SCENARIOS = ("warm", "cold", "new-worktree", "cross-machine", "invalidated")
ARMS = ("original", "candidate")


def select(project, root):
    def git(*args):
        return subprocess.check_output(["git", "-C", root, *args], env={
            **os.environ, "GIT_OPTIONAL_LOCKS": "0",
            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
        })

    anchor = git("rev-parse", "HEAD").decode().strip()
    history = git("rev-list", "--no-merges", "--max-count=500", "--parents", anchor)
    cases = []
    for line in history.decode().splitlines():
        if len(line.split()) != 2:
            continue
        head, base = line.split()
        names = git("diff", "--no-renames", "--name-only", "-z", base, head)
        count = names.count(b"\0")
        if 1 <= count <= 5:
            cases.append(dict(project=project, anchor=anchor, head=head, base=base, files=count))
        if len(cases) == 30:
            return cases
    raise ValueError(f"{project}: fewer than 30 local changes among the last 500 commits")


def run(driver, sample, scenario, arm):
    request = dict(sample=sample, scenario=scenario, arm=arm)
    with tempfile.TemporaryDirectory(prefix="verify-replay-") as scratch:
        env = dict(os.environ, HARNESS_HOME=scratch, GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_CONFIG_NOSYSTEM="1")

        def invoke(action):
            return subprocess.run([driver, action], cwd=scratch, input=json.dumps(request),
                                  stdout=subprocess.PIPE, text=True, env=env)

        try:
            prepared = invoke("prepare")
            prepared.check_returncode()
            start = json.loads(prepared.stdout)
            for key in ("head", "base", "host", "toolchain", "cache_snapshot", "command"):
                if not start.get(key):
                    raise ValueError(f"missing {key}")
            if start.get("entry") not in ("direct", "harness"):
                raise ValueError("unknown entry")
            if any(start[key] != sample[key] for key in ("head", "base")):
                raise ValueError("driver prepared a different change")
            begin = time.monotonic_ns()
            proc = invoke("verify")
            elapsed = time.monotonic_ns() - begin
            return dict(start=start, elapsed_ns=elapsed, exit=proc.returncode,
                        result=json.loads(proc.stdout or "{}"))
        finally:
            invoke("cleanup").check_returncode()


def pair(cases, driver, scenario, output):
    with output.open("x", encoding="utf-8") as stream:
        for i, sample in enumerate(cases):
            order = ARMS if i % 2 == 0 else ARMS[::-1]
            row = dict(sample=sample, scenario=scenario, order=order)
            for arm in order:
                row[arm] = run(driver.resolve(), sample, scenario, arm)
            print(json.dumps(row), file=stream, flush=True)


def usable(result):
    checks, stages = result.get("checks"), result.get("stages_ms")
    return (result.get("evidence") and isinstance(checks, dict) and checks
            and all(v == "pass" for v in checks.values())
            and isinstance(stages, dict) and stages
            and all(type(v) in (float, int) and math.isfinite(v) and v >= 0 for v in stages.values())
            and "fallback" in result
            and (result["fallback"] is None or isinstance(result["fallback"], str) and result["fallback"].strip())
            and type(result.get("remote_hit")) is bool)


def summarize(rows):
    times = {}
    invalid = misses = fallback = remote = 0
    for arm in ARMS:
        ms = sorted(r[arm]["elapsed_ns"] / 1e6 for r in rows)
        if not all(math.isfinite(t) and t > 0 for t in ms):
            raise ValueError("invalid wall time")
        stages = {}
        for row in rows:
            result = row[arm]["result"]
            if usable(result):
                for key, elapsed in result["stages_ms"].items():
                    stages.setdefault(key, []).append(elapsed)
        times[arm] = dict(median_ms=median(ms), p95_ms=ms[math.ceil(len(ms) * .95) - 1],
                          stages={k: dict(runs=len(v), median_ms=median(v)) for k, v in stages.items()})
    for row in rows:
        old, new = (row[arm] for arm in ARMS)
        a, b = (v["result"] for v in (old, new))
        remote += b.get("remote_hit") is True
        fallback += bool(b.get("fallback"))
        bad = any(old["start"][k] != new["start"][k]
                  for k in ("host", "toolchain", "cache_snapshot", "entry"))
        bad |= any(v["exit"] != 0 or not usable(v["result"]) for v in (old, new))
        for v in old, new:
            if "checks" in v["start"]:
                bad |= v["start"]["checks"] != sorted(v["result"].get("checks") or {})
        bad |= old["start"].get("checks") != new["start"].get("checks")
        required, covered = a.get("checks"), b.get("checks")
        omitted = (isinstance(required, dict) and
                   (not isinstance(covered, dict) or not required.items() <= covered.items()))
        misses += int(omitted or (old["exit"] != 0 and new["exit"] == 0))
        invalid += int(bad or omitted)
    ratio = times["candidate"]["median_ms"] / times["original"]["median_ms"]
    return dict(times, pairs=len(rows), invalid=invalid, discrepancies=misses, ratio=ratio,
                fallback_rate=fallback / len(rows), remote_hit_rate=remote / len(rows),
                timing_target_met=len(rows) >= 30 and not invalid and ratio <= .1)


def report(cases, rows):
    if [r["sample"] for r in rows] != cases or len({r["scenario"] for r in rows}) != 1:
        raise ValueError("mismatched scenarios, missing or reordered samples")
    groups = {}
    for i, row in enumerate(rows):
        if tuple(row["order"]) != (ARMS if i % 2 == 0 else ARMS[::-1]):
            raise ValueError("arms did not alternate")
        for arm in ARMS:
            if any(row[arm]["start"][k] != row["sample"][k] for k in ("head", "base")):
                raise ValueError("results from another change")
        key = row["sample"]["project"], row["original"]["start"]["entry"]
        groups.setdefault(key, []).append(row)
    ok = True
    for (project, entry), group in groups.items():
        stats = summarize(group)
        print(json.dumps(dict(project=project, scenario=group[0]["scenario"], entry=entry, **stats)))
        ok &= stats["timing_target_met"]
    return 0 if ok else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="action", required=True)
    select_cmd = commands.add_parser("select")
    for project in PROJECTS:
        select_cmd.add_argument(project)
    pairs = commands.add_parser("pair")
    pairs.add_argument("cases", type=Path)
    pairs.add_argument("driver", type=Path)
    pairs.add_argument("scenario", choices=SCENARIOS)
    pairs.add_argument("output", type=Path)
    summary = commands.add_parser("report")
    summary.add_argument("cases", type=Path)
    summary.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.action == "select":
        print(json.dumps([s for project in PROJECTS for s in select(project, vars(args)[project])], indent=2))
        return
    cases = json.loads(args.cases.read_text())
    if not cases or len({(s["project"], s["head"]) for s in cases}) != len(cases):
        parser.error("expected distinct samples")
    if args.action == "pair":
        pair(cases, args.driver, args.scenario, args.output)
    else:
        return report(cases, [json.loads(line) for line in args.output.read_text().splitlines()])


if __name__ == "__main__":
    raise SystemExit(main())
