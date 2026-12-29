#!/usr/bin/env python3
"""Stop a process group this experiment started: SIGTERM, wait for it to go, SIGKILL.

Used as the recorded cleanup command of a dev-server/watcher/browser lease so a crashed
owner still leaves no listener or child behind. A zombie holds nothing and is not
"alive"; macOS refuses killpg on a zombie-only group (EPERM), so membership is read
from `ps` instead. Exits 0 when the group has no live process left.
Standard library only.
"""

import os
import signal
import subprocess
import sys
import time


def live_members(pgid: int) -> list[tuple[int, str]]:
    """(pid, state) of non-zombie processes whose process group is `pgid`."""
    result = subprocess.run(
        ["ps", "-axo", "pid=,pgid=,stat="], capture_output=True, text=True
    )
    live = []
    for line in result.stdout.splitlines():
        parts = line.split()
        if len(parts) < 3:
            continue
        try:
            pid = int(parts[0])
            group = int(parts[1])
        except ValueError:
            continue
        state = parts[2]
        if group == pgid and not state.startswith("Z") and not state.startswith("X"):
            live.append((pid, state))
    return live


def signal_group(pgid: int, sig: int) -> None:
    try:
        os.killpg(pgid, sig)
    except (ProcessLookupError, PermissionError):
        # Gone, or only zombies left (macOS EPERM): nothing this group can still do.
        pass


def main() -> int:
    if len(sys.argv) != 2:
        sys.stderr.write("usage: stop_group.py <pgid>\n")
        return 2
    pgid = int(sys.argv[1])
    if not live_members(pgid):
        return 0
    signal_group(pgid, signal.SIGTERM)
    deadline = time.monotonic() + 2.0
    while time.monotonic() < deadline and live_members(pgid):
        time.sleep(0.05)
    if live_members(pgid):
        signal_group(pgid, signal.SIGKILL)
        # Nobody refuses that one. How soon they are gone is the machine's business; harness waits ten minutes.
        deadline = time.monotonic() + 300.0
        while time.monotonic() < deadline and live_members(pgid):
            time.sleep(0.05)
    return 0 if not live_members(pgid) else 1


if __name__ == "__main__":
    sys.exit(main())
