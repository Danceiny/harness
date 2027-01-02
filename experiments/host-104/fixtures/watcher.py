#!/usr/bin/env python3
"""A file watcher stand-in: records which paths under --root it would watch,
excluding generated trees (--exclude), then sleeps. Standard library only.
Exits when --root or the directory of --state is gone, so a killed test does
not leave a watcher behind.
"""

import argparse
import json
import os
import signal
import sys
from pathlib import Path

from lifetime import sleep_while_present


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--state", required=True)
    parser.add_argument("--exclude", default="")
    args = parser.parse_args()

    excluded = sorted({part for part in args.exclude.split(",") if part})
    root = Path(args.root)
    watched = []
    for base, dirs, files in os.walk(root):
        rel_base = Path(base).relative_to(root)
        if rel_base.parts and rel_base.parts[0] in excluded:
            dirs[:] = []
            continue
        dirs[:] = sorted(name for name in dirs if name not in excluded)
        for name in sorted(files):
            relative = (rel_base / name).as_posix()
            watched.append(relative)
    state = {"pid": os.getpid(), "watched": sorted(watched), "excluded": excluded}
    target = Path(args.state)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(".tmp")
    tmp.write_text(json.dumps(state), encoding="utf-8")
    os.replace(tmp, target)

    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    sleep_while_present(root, target.parent)


if __name__ == "__main__":
    main()
