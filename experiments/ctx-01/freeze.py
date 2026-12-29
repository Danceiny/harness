#!/usr/bin/env python3
"""Write the digests of everything the main run reads into protocol.json, or check them (`--check`)."""

import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
INPUTS = ["cases.json", "context.json", "rules.txt", "run.py", "client.py", "score.py"]


def digests():
    found = {}
    for name in INPUTS:
        with open(os.path.join(HERE, name), "rb") as handle:
            found[name] = hashlib.sha256(handle.read()).hexdigest()
    return found


def main():
    path = os.path.join(HERE, "protocol.json")
    with open(path, encoding="utf-8") as handle:
        protocol = json.load(handle)
    if "--check" in sys.argv[1:]:
        changed = [name for name, digest in digests().items() if protocol["frozen"].get(name) != digest]
        # A change after the freeze is allowed only when it is written down with its reason.
        told = {name for amendment in protocol.get("amendments", []) for name in amendment["files"]}
        silent = [name for name in changed if name not in told]
        if silent:
            sys.exit("changed since the freeze and not explained: " + ", ".join(silent))
        print("inputs as frozen" if not changed else "changed since the freeze, explained: " + ", ".join(changed))
        return
    protocol["frozen"] = digests()
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(protocol, handle, ensure_ascii=False, indent=2)
        handle.write("\n")


if __name__ == "__main__":
    main()
