"""Keep a host-104 fixture alive only while the test tree that started it is still there.

These processes start in their own session, so a killed test leaves them running.
The lease lives in a scratch home that disappears with that tree, and `harness gc`
on the real home cannot see them. Exiting when the watched path is gone is the
fixture's own cleanup; it does not scan the host for other processes.
"""

from __future__ import annotations

import time
from pathlib import Path


def missing(path: str | Path | None) -> bool:
    if path is None:
        return False
    return not Path(path).exists()


def sleep_while_present(*paths: str | Path | None, interval: float = 0.2) -> None:
    watched = [path for path in paths if path]
    while True:
        if any(missing(path) for path in watched):
            return
        time.sleep(interval)
