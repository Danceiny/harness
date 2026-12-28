#!/usr/bin/env python3
"""Check synthetic review claims against a snapshot of the revision they were made about.

    python3 -B audit.py SNAPSHOT.json

The snapshot is `{"revision": ..., "files": {path: [line, ...]}, "claims": [{id, file, line,
quote}]}`. A claim is matched when its quote is the whole text of the named line in the snapshot.
Prints one canonical JSON object: the claims that do not match, how many there are, and the
revision. Standard library only; nothing is written; the output is the same on every run.
"""
import json
import sys


def audit(snapshot):
    files = snapshot.get("files", {})
    findings = []
    claims = snapshot.get("claims", [])
    for claim in claims:
        lines = files.get(claim["file"], [])
        number = claim["line"]
        present = 1 <= number <= len(lines) and lines[number - 1] == claim["quote"]
        if not present:
            findings.append({"claim": claim["id"], "file": claim["file"], "line": number})
    return {"revision": snapshot.get("revision"), "claims": len(claims), "findings": findings,
            "unmatched": len(findings)}


def main(argv):
    if len(argv) != 2:
        print("usage: audit.py SNAPSHOT.json", file=sys.stderr)
        return 2
    with open(argv[1], "r", encoding="utf-8") as handle:
        snapshot = json.load(handle)
    print(json.dumps(audit(snapshot), sort_keys=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
