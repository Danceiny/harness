#!/usr/bin/env python3
"""Count synthetic delivery records by type and by whether a gate run is recorded.

    python3 -B tally.py INPUT.json

Reads one JSON file (a list of records with `id`, `type` and `gated`) and prints one canonical
JSON object: the count per type, the count without a gate run, and the number of records. Standard
library only; nothing is written; the output is the same on every run and every machine.
"""
import json
import sys


def tally(records):
    by_type = {}
    ungated = 0
    for record in records:
        by_type[record["type"]] = by_type.get(record["type"], 0) + 1
        if not record.get("gated"):
            ungated += 1
    return {"records": len(records), "by_type": by_type, "ungated": ungated}


def main(argv):
    if len(argv) != 2:
        print("usage: tally.py INPUT.json", file=sys.stderr)
        return 2
    with open(argv[1], "r", encoding="utf-8") as handle:
        records = json.load(handle)
    print(json.dumps(tally(records), sort_keys=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
