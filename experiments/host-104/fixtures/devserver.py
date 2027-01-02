#!/usr/bin/env python3
"""A dev server owner: starts a local HTTP listener child in its own process group
and sleeps. Killing only the owner (SIGKILL) leaves the listener orphaned on
purpose, so the lease's recorded cleanup (kill the process group) can be tested.
No network beyond 127.0.0.1; no dependency outside the standard library.

If the directory of --state disappears, the owner stops its listener and exits.
A SIGKILL of the owner still leaves the listener, because that is the crash the
reclaim tests exercise.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
from pathlib import Path

from lifetime import missing, sleep_while_present

LISTENER = Path(__file__).resolve().parent / "listener.py"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--state", required=True)
    args = parser.parse_args()

    target = Path(args.state)
    child = subprocess.Popen(
        [
            sys.executable,
            str(LISTENER),
            "--port",
            str(args.port),
            "--host",
            "127.0.0.1",
            "--until-missing",
            str(target.parent),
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
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(".tmp")
    tmp.write_text(json.dumps(state), encoding="utf-8")
    os.replace(tmp, target)

    def stop(_signum, _frame):
        # A plain SIGTERM to the owner leaves the child behind, like a crashed owner would.
        sys.exit(0)

    signal.signal(signal.SIGTERM, stop)
    sleep_while_present(target.parent)
    if missing(target.parent) and child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=1)
        except subprocess.TimeoutExpired:
            child.kill()


if __name__ == "__main__":
    main()
