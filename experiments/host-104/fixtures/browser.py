#!/usr/bin/env python3
"""A browser stand-in: holds a profile directory, writes cookies into it and
sleeps. It never opens a window or talks to a network; it stands in for the
profile/cookie isolation and for a process that can crash. Standard library only.
Exits when the profile or the directory of --state is gone.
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
    parser.add_argument("--profile", required=True)
    parser.add_argument("--state", required=True)
    parser.add_argument("--cookie", action="append", default=[], help="name=value")
    args = parser.parse_args()

    profile = Path(args.profile)
    profile.mkdir(parents=True, exist_ok=True)
    # Downloads live beside the cookie jar, inside the same profile, so they are isolated too.
    (profile / "Downloads").mkdir(parents=True, exist_ok=True)
    jar = profile / "Cookies"
    cookies = {}
    if jar.is_file():
        try:
            cookies = json.loads(jar.read_text(encoding="utf-8"))
        except ValueError:
            cookies = {}
    for item in args.cookie:
        if "=" in item:
            name, value = item.split("=", 1)
            cookies[name] = value
    jar.write_text(json.dumps(cookies, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    state = {
        "pid": os.getpid(),
        "profile": str(profile),
        "cookies": sorted(cookies),
        "pgid": os.getpgid(0),
    }
    target = Path(args.state)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(".tmp")
    tmp.write_text(json.dumps(state), encoding="utf-8")
    os.replace(tmp, target)

    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    sleep_while_present(profile, target.parent)


if __name__ == "__main__":
    main()
