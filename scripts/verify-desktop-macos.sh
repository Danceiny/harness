#!/bin/sh
# Optional local preflight for busy Macs. Run directly before the desktop
# benchmark. Queueing here does not consume the project's verify deadline.
# No test selection or timeout changes in make verify or in CI.
set -eu
cd "$(dirname "$0")/.."
exec python3 - "$@" <<'PY'
import argparse
import fcntl
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import time

parser = argparse.ArgumentParser(prog="verify-desktop-macos.sh", description="Wait for local Rust suites, then run make verify in a scratch home.")
parser.add_argument("--wait-seconds", type=int, default=1800, help="maximum wait to start, 0 fails fast")
args = parser.parse_args()
if args.wait_seconds < 0:
    parser.error("--wait-seconds must be non-negative")

# Each isolated HARNESS_HOME has its own queue. Coordinate simultaneous
# preflights and also notice already-running suites from other checkouts.
# Never terminate another process or trust a stale pid file.
def active_suite():
    rows = subprocess.check_output(["ps", "-xww", "-o", "pid=,stat=,command="], text=True, errors="replace")
    for line in rows.splitlines():
        fields = line.split(None, 2)
        if len(fields) != 3 or fields[1].startswith("Z"):
            continue
        if re.match(r"^(?:\S*/)?(?:ba)?sh\s+(?:\S*/)?rust-test\.sh(?:\s|$)", fields[2]):
            return fields[0]
    return None

deadline = time.monotonic() + args.wait_seconds
tmp = Path(tempfile.gettempdir())
lock_path = tmp / f"harness-desktop-verify-{os.getuid()}.lock"
fd = os.open(lock_path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
info = os.fstat(fd)
if info.st_uid != os.getuid() or not stat.S_ISREG(info.st_mode):
    sys.exit("Unsafe preflight lock")
reported = False
while True:
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        pid = active_suite()
        if not pid:
            break
        reason = f"Rust suite (pid {pid})"
    except BlockingIOError:
        reason = "another desktop preflight"
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        print(f"Still waiting for {reason}. No tests ran.", file=sys.stderr)
        sys.exit(75)
    if not reported:
        print(f"Waiting for {reason} before make verify", file=sys.stderr, flush=True)
        reported = True
    time.sleep(min(5, remaining))

env = os.environ.copy()
for key in ("HARNESS_PLACE_SLOT", "HARNESS_PLACE_SLOT_PID", "HARNESS_SESSION"):
    env.pop(key, None)
env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
with tempfile.TemporaryDirectory(prefix="desktop-verify-") as home:
    env.update(HOME=home, HARNESS_HOME=os.path.join(home, ".harness"),
               HARNESS_PLACE_SLOTS="1", HARNESS_TEST_JOBS="3", RUST_TEST_THREADS="2")
    os.mkdir(env["HARNESS_HOME"], 0o700)
    print("Running make verify (one slot, three jobs, two threads per job)", flush=True)
    result = subprocess.run(["make", "verify"], env=env, stdin=subprocess.DEVNULL)
    sys.exit(result.returncode if result.returncode >= 0 else 128 - result.returncode)
PY
