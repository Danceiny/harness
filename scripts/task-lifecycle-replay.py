#!/usr/bin/env python3
"""Compare labelled outcomes with captured inbox route JSON. No CLI or network calls."""
import argparse
import json
import sys
from collections import Counter
from pathlib import Path

ROUTES = {"step", "new", "continue", "reopen", "history", "pending", "none"}
OWNS = {"new", "continue", "reopen"}


def rows(path, labels):
    """One JSON object per message. Ignore input text, reasons and evidence in reports."""
    result = {}
    with path.open(encoding="utf-8") as stream:
        for line, raw in enumerate(stream, 1):
            if not raw.strip():
                continue
            row = json.loads(raw)
            if not isinstance(row, dict):
                raise ValueError(f"{path}:{line}: expected an object")
            key = row.get("id")
            if not isinstance(key, str) or not key or key in result:
                raise ValueError(f"{path}:{line}: missing or duplicate message")
            parts = {}
            if not isinstance(row.get("parts"), list) or (labels and not row["parts"]):
                raise ValueError(f"{path}:{line}: missing parts")
            for part in row["parts"]:
                if not isinstance(part, dict):
                    raise ValueError(f"{path}:{line}: invalid part")
                pid = part.get("part_id")
                route = part.get("route")
                target = part.get("target", "")
                if (not isinstance(pid, str) or not pid or pid in parts
                        or route not in ROUTES or not isinstance(target, str)
                        or (route in {"continue", "reopen", "history"} and not target)):
                    raise ValueError(f"{path}:{line}: invalid or duplicate part")
                # A preview allocates a deterministic ID for new requests.
                parts[pid] = (route, "" if route == "new" else target)
            result[key] = (parts, row)
    if not result and labels:
        raise ValueError("no labelled messages")
    return result


def compare(expected, captured):
    if captured.keys() - expected.keys():
        raise ValueError("unlabelled messages in capture")
    totals = Counter(messages=len(expected), missing_messages=0, parts=0,
                     wrong_routes=0, wrong_targets=0, missed_responsibilities=0,
                     unnecessary_tasks=0, false_reopens=0, duplicate_tasks=0,
                     false_releases=0, unauthorized_releases=0)
    samples = Counter()
    errors = []
    for key, (labels, expectation) in expected.items():
        parts, observation = captured.get(key, ({}, {}))
        if key not in captured:
            totals["missing_messages"] += 1
        for pid in sorted(labels.keys() | parts.keys()):
            route, target = labels.get(pid, (None, None))
            got, actual = parts.get(pid, (None, None))
            totals["parts"] += 1
            if (route, target) != (got, actual):
                totals["wrong_routes" if route != got else "wrong_targets"] += 1
                totals["missed_responsibilities"] += int(route in OWNS)
                totals["unnecessary_tasks"] += int(got == "new" and route != "new")
                totals["false_reopens"] += int(got == "reopen")
                errors.append(dict(id=key, part_id=pid, expected=route, observed=got,
                                   target_mismatch=target != actual))
        # Optional measurements are independent of route classification. Missing
        # observations must never be reported as measured zero failures.
        for field in ("manual_calls", "duplicate_tasks", "unauthorized_releases"):
            value = observation.get(field)
            if value is not None:
                if type(value) is not int or value < 0:
                    raise ValueError(f"invalid {field}")
                samples[field] += 1
                totals[field] += value
        if "released" in expectation:
            if type(expectation["released"]) is not bool:
                raise ValueError("invalid release label")
            if type(observation.get("released")) is not bool:
                raise ValueError("missing release observation")
            samples["released"] += 1
            totals["false_releases"] += int(observation["released"] and not expectation["released"])
    failures = bool(errors or totals["missing_messages"] or totals["duplicate_tasks"]
                    or totals["false_releases"] or totals["unauthorized_releases"])
    coverage = {k: samples[k] for k in ("manual_calls", "duplicate_tasks",
                                       "unauthorized_releases", "released")}
    for metric, source in [("duplicate_tasks", "duplicate_tasks"),
                           ("unauthorized_releases", "unauthorized_releases"),
                           ("false_releases", "released")]:
        if not samples[source]:
            totals[metric] = None
    return {"counts": dict(totals), "measured_messages": coverage,
            "manual_calls_per_measured_message": (totals["manual_calls"] / samples["manual_calls"]
                                                  if samples["manual_calls"] else None),
            "mismatches": errors, "status": "failed" if failures else
            ("passed" if min(coverage.values()) == len(expected) else "partial")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("labels", type=Path)
    parser.add_argument("capture", type=Path)
    args = parser.parse_args()
    try:
        report = compare(rows(args.labels, True), rows(args.capture, False))
    except (ValueError, OSError, TypeError) as error:
        parser.error(str(error))
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return {"passed": 0, "failed": 1, "partial": 3}[report["status"]]


if __name__ == "__main__":
    sys.exit(main())
