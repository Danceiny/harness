#!/usr/bin/env python3
"""Measure one isolated DoD replay arm. Use identical labels for both arms.

    python3 scripts/dod-metrics.py labels.jsonl attempts.jsonl

Each task has one label at a fixed final state. Use opaque task names and
relative repository paths. Null means a deliberately unresolved label.
    {"task":"B","should_close":true,"should_verify":{".":false}}
Record each attempt starting at 1, including the actual exit of 'done' as
'closed'. Copy 'results' from that evaluation's dod-last.json. Optional
check, no_run and stop rows can use the same attempt number and the results
of their own evaluation. Keep one row per task, attempt and entry.
Never infer closure from 'dod check' or a Stop.
    {"task":"B","attempt":1,"entry":"done","closed":true,"results":[{"id":"untouched"}]}

Each real invocation carries 'invocation_id' and 'elapsed_ms'. A split
gate uses 'invocations' with one record per command. For old
binaries, add independently measured invocations (an empty list for none).
Attempt 1 is the primary report. Each retry has a separate report.
Null rates mean the denominator was zero or observations were missing.
The summary omits raw command logs.
"""
import argparse
import json
import math
from collections import defaultdict


def rate(count, total, complete):
    return dict(count=count, total=total, rate=count / total if complete and total else None)


def index(rows, labels=False):
    entries = {}
    for row in rows:
        task = row["task"]
        if not isinstance(task, str) or not task:
            raise ValueError("expected a task name")
        if labels:
            key = task
            expected = row["should_verify"]
            if not isinstance(expected, dict) or any(
                x is not None and type(x) is not bool
                for x in [row["should_close"], *expected.values()]
            ):
                raise ValueError("labels must be booleans or null")
        else:
            attempt, entry = row["attempt"], row["entry"]
            if type(attempt) is not int or attempt < 1 or entry not in ("done", "stop", "no_run", "check"):
                raise ValueError("invalid attempt or entry")
            key = attempt, task, entry
        if key in entries and entries[key] != row:
            raise ValueError("conflicting duplicates for the same sample")
        entries[key] = row
    return entries


def invocations(item):
    """Missing telemetry on a verify item cannot establish a zero."""
    if "invocations" in item:
        calls = item["invocations"]
        if not isinstance(calls, list) or not all(isinstance(call, dict) for call in calls):
            raise ValueError("invocations must be a list of measurements")
        return calls
    if "invocation_id" in item:
        return [item]
    if item.get("status") == "skip" or item.get("reason") in {
        "verification_cached", "verification_not_run", "verification_stale",
        "verification_not_applicable", "verification_blocked",
    }:
        return []
    return None


def measure(labels, observations, seen):
    accepted, rejected, eligible = [], [], 0
    exempt, triggered = set(), set()
    missing_closure, missing_checks, missing_time, unknown = [], [], [], []
    unresolved = set()
    measured_ms = 0
    for task, label in labels.items():
        entries = observations.get(task, {})
        closed = entries.get("done", {}).get("closed")
        expected = label["should_close"]
        if type(closed) is not bool:
            missing_closure.append(task)
        if expected is True:
            eligible += 1
            if closed is False:
                rejected.append(task)
        elif expected is False and closed is True:
            accepted.append(task)
        elif expected is None:
            unknown.append([task, None])

        records, formal = defaultdict(list), set()
        for entry, row in entries.items():
            for item in row.get("results", []):
                kind, _, suffix = item["id"].partition("@")
                repo = item.get("repository") or suffix or "."
                if item.get("ownership") in ("unknown", "conflict") and repo in label["should_verify"]:
                    unresolved.add((task, repo))
                if kind in ("untouched", "verify"):
                    records[repo].append((kind, item))
                    if entry == "done":
                        formal.add(repo)
        required = label["should_verify"]
        if records.keys() - required.keys():
            raise ValueError("observed repository has no label")
        for repo, should_verify in required.items():
            key = task, repo
            if should_verify is None:
                unknown.append(key)
                continue
            if not should_verify:
                exempt.add(key)
            # A Stop or earlier inspection cannot replace the closing verdict.
            if repo not in formal:
                missing_checks.append(key)
            for kind, item in records[repo]:
                if kind == "untouched":
                    continue
                calls = invocations(item)
                if calls is None:
                    missing_checks.append(key)
                    continue
                for call in calls:
                    ident = call.get("invocation_id")
                    if not isinstance(ident, str) or not ident:
                        missing_checks.append(key)
                        continue
                    ms = call.get("elapsed_ms")
                    invocation = task, repo, ident
                    if invocation in seen:
                        if seen[invocation] != ms:
                            raise ValueError("inconsistent duration for one invocation")
                        continue
                    seen[invocation] = ms
                    if should_verify:
                        continue
                    triggered.add(key)
                    if type(ms) not in (float, int) or not math.isfinite(ms) or ms < 0:
                        missing_time.append(invocation)
                    else:
                        measured_ms += ms
    return dict(
        unrelated_verify=rate(len(triggered), len(exempt), not missing_checks),
        false_refusal=rate(len(rejected), eligible, not missing_closure),
        false_acceptances=sorted(accepted),
        wasted_ms=None if missing_time or missing_checks else measured_ms,
        measured_wasted_ms=measured_ms,
        unknown=unknown, unresolved_ownership=sorted(unresolved), missing_closure=missing_closure,
        missing_verification=sorted(set(missing_checks)), missing_duration=missing_time,
    )


def summarize(labels, rows):
    expected = index(labels, labels=True)
    if not expected:
        raise ValueError("no labeled tasks")
    attempts = defaultdict(lambda: defaultdict(dict))
    for (attempt, task, entry), row in index(rows).items():
        if task not in expected:
            raise ValueError("observed task has no label")
        attempts[attempt][task][entry] = row
    seen = {}
    first = measure(expected, attempts.pop(1, {}), seen)
    retries = {}
    for number in sorted(attempts):
        observations = attempts[number]
        labels = {task: expected[task] for task in observations}
        retries[str(number)] = measure(labels, observations, seen)
    return dict(first=first, retries=retries)


def read(path):
    with open(path, encoding="utf-8") as stream:
        return [json.loads(line) for line in stream if line.strip()]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("labels")
    parser.add_argument("attempts")
    args = parser.parse_args()
    try:
        print(json.dumps(summarize(read(args.labels), read(args.attempts)), indent=2, allow_nan=False))
    except (ValueError, KeyError, TypeError, OSError) as error:
        parser.error(str(error))
