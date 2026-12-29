#!/usr/bin/env python3
"""Inventory only. Never run a command found in the catalog."""
import collections
import os
import json
import re
import subprocess
import sys

# Ordered lexical hints, never a permission policy. The complete path is the identity.
HINTS = {
    "access-review": "auth login logout grant revoke approve reject authorize permission",
    "compensate-review": "undo rollback revert restore",
    "claim-review": "claim reserve lock",
    "unclaim-review": "unclaim release unlock",
    "prepare-review": "create update set add delete remove import deploy publish enable disable upgrade",
    "act-review": "run execute trigger retry send submit start stop cancel apply upload",
    "health-review": "health ping",
    "discover-review": "list search find",
    "observe-review": "status watch wait metric log trace",
    "identify-review": "get describe show detail read query",
}


def inventory(doc):
    if doc["status"] != "success" or doc.get("error"):
        raise ValueError
    paths, parents = set(), set()
    for entry in doc["data"]["commands"]:
        path = entry["path"]
        if not re.fullmatch(r"[A-Za-z0-9_.-]+(?: [A-Za-z0-9_.-]+)*", path) or path in paths:
            raise ValueError
        paths.add(path)
        parent = path
        while " " in parent:
            parent = parent.rsplit(" ", 1)[0]
            parents.add(parent)
    if not paths:
        raise ValueError
    result = {}
    for path in sorted(paths):
        verb = path.split()[-1].split("-")[0]
        hint = next((name for name, words in HINTS.items() if verb in words.split()), "unclassified")
        if path in parents:
            hint = "branch"
        result[path] = hint
    return result


def answer(req):
    if req.get("v") != 1 or req.get("op") not in ("identify", "health"):
        return dict(ok=False, code="unsupported", error="Only protocol 1 local reads")
    if req.get("instance") not in (None, "", "local"):
        return dict(ok=False, code="not_found", error="Only local is available")
    reader = os.environ["CATALOG_READER"]
    if not os.path.isabs(reader):
        raise ValueError
    output = subprocess.run([reader], check=True, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            timeout=max(0, req["deadline_s"] - 1))
    doc = json.loads(output.stdout)
    paths = inventory(doc)
    if req["op"] == "health":
        return dict(ok=True)
    counts = collections.Counter(paths.values())
    facts = {"client.catalog.paths": len(paths), "client.catalog.branches": counts["branch"],
             "client.catalog.leaves": len(paths) - counts["branch"]}
    for hint in list(HINTS) + ["unclassified"]:
        facts["client.catalog.hint." + hint] = counts[hint]
    # Only operator-supplied public aliases can cross the adapter boundary.
    for alias, path in doc.get("probes", {}).items():
        if not re.fullmatch(r"cap-[0-9]{3}", alias):
            raise ValueError
        facts["client.catalog." + alias] = "yes" if path in paths else "no"
    keys = req.get("keys") or []
    selected = {k: {"value": str(v)} for k, v in facts.items() if not keys or any(
        k == pat or (pat.endswith(".*") and k.startswith(pat[:-1])) for pat in keys)}
    if not selected:
        return dict(ok=False, code="not_found", error="Unknown catalog fact")
    return dict(ok=True, instances=["local"], facts=selected)


if __name__ == "__main__":
    try:
        print(json.dumps(answer(json.load(sys.stdin))))
    except (ValueError, KeyError, AttributeError, TypeError, OSError, subprocess.SubprocessError):
        print(json.dumps(dict(ok=False, code="unavailable", error="Cannot read local catalog")))
