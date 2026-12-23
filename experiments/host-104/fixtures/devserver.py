#!/usr/bin/env python3
"""A dev server owner: starts a local HTTP listener child in its own process group
and sleeps. Killing only the owner (SIGKILL) leaves the listener orphaned on
purpose, so the lease's recorded cleanup (kill the process group) can be tested.
No network beyond 127.0.0.1; no dependency outside the standard library.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--root", required=True)
    parser.add_argument("--state", required=True)
    args = parser.parse_args()

    child = subprocess.Popen(
        [
            sys.executable,
            "-m",
            "http.server",
            str(args.port),
            "--bind",
            "127.0.0.1",
            "--directory",
            args.root,
        ],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    state = {
        "owner": os.getpid(),
        "child": child.pid,
        "port": args.port,
        "pgid": os.getpgid(0),
    }
    target = Path(args.state)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(".tmp")
    tmp.write_text(json.dumps(state), encoding="utf-8")
    os.replace(tmp, target)

    def stop(_signum, _frame):
        # A plain SIGTERM to the owner leaves the child behind, like a crashed owner would.
        sys.exit(0)

    signal.signal(signal.SIGTERM, stop)
    while True:
        time.sleep(0.2)


if __name__ == "__main__":
    main()
