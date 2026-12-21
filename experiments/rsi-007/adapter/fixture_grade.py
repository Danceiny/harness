#!/usr/bin/env python3
"""Offline fixture check for the RSI-007 Gear adapter (SIMULATED — not a real task).

Three toy checks over a playbook text, keyed by the same batch task ids as the real batch, used
only by the offline fixture run so the adapter's Gear ACE loop can be exercised with no network,
no model call and no cargo build. Each check exits 0 when the playbook text contains the phrase
the toy task asks for, 1 otherwise, so it is recorded through `harness prove` like a real
acceptance script. Nothing here measures a real task: the fixture exists to prove the adapter
wiring (propose → evaluate → reflect → update playbook → candidate → rsi check).

  fixture_grade.py --playbook FILE --task TASK_ID
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

REQUIRED = {
    "rsi-149ef6c5": ("minimal edit", "toy task: the playbook should say to make the minimal edit first"),
    "rsi-23e3844a": ("narrow test", "toy task: the playbook should say to run one narrow test"),
    "rsi-41d866fd": ("two-sentence summary", "toy task: the playbook should say to close with a two-sentence summary"),
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--playbook", required=True)
    parser.add_argument("--task", required=True)
    args = parser.parse_args()
    if args.task not in REQUIRED:
        print(f"unknown fixture task {args.task}", file=sys.stderr)
        return 2
    needle, why = REQUIRED[args.task]
    text = Path(args.playbook).read_text(encoding="utf-8").lower()
    if needle in text:
        print(f"ok - fixture {args.task}: playbook contains {needle!r} (SIMULATED)")
        return 0
    print(f"not ok - fixture {args.task}: playbook lacks {needle!r} ({why}) (SIMULATED)")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
