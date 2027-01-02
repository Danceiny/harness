#!/usr/bin/env python3
"""Check voluntary telemetry across isolated fresh, upgrade and reinstall flows.

python3 tests/telemetry-install.py --previous /path/to/older/harness
Runs two local checksummed release packages. No user profile is changed.
"""

import argparse
import json
import os
import pty
import select
import time
from pathlib import Path
import runpy
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
helpers = runpy.run_path(str(ROOT / "tests/followup-install.py"))
pack, install, run = [helpers[name] for name in ("pack", "install", "run")]
environment, require = helpers["environment"], helpers["require"]


def interactive(site, binary):
    # Keep the slave open until we have read the bounded "whoami" output.
    master, slave = pty.openpty()
    try:
        os.write(master, b"\n")
        # Drain the disclosure while the child writes. A macOS PTY can
        # block before whoami exits if its output buffer is full.
        output = bytearray()
        with subprocess.Popen([binary, "whoami"], stdin=slave, stdout=slave, stderr=slave,
                              env=environment(site), cwd=site / "project") as child:
            deadline = time.monotonic() + 30
            try:
                while child.poll() is None:
                    if time.monotonic() >= deadline:
                        raise subprocess.TimeoutExpired(child.args, 30)
                    if select.select([master], [], [], 0.05)[0]:
                        output.extend(os.read(master, 4096))
            finally:
                if child.poll() is None:
                    child.kill()
            require(child.returncode == 0, "interactive command failed")
        while select.select([master], [], [], 0)[0]:
            output.extend(os.read(master, 4096))
        return b"Enter to decline" in output
    finally:
        os.close(master)
        os.close(slave)


def exercise(site, package, previous=None):
    environment(site)
    config = site / "project/.harness/project.toml"
    config.parent.mkdir()
    config.write_text('[project]\nid = "private-project"\nname = "test"\n')
    if previous:
        install(site, previous)
    binary = install(site, package)

    def invoke(*args, data=None):
        return run(site, binary, *args, data=data, project=True)

    def preview(expected):
        data = json.loads(invoke("telemetry", "preview"))
        require(data["mode"] == expected and data["sending"] is False, data)
        require(not any(data[key] for key in ("pending", "queued", "today", "breakdown")), data)
        return data["local"]

    require(not preview("off"), "unexpected telemetry on installation")
    invoke("whoami")
    require(not preview("off"), "default collected statistics")
    attempt = subprocess.run([binary, "telemetry", "enable"], cwd=site / "project",
                             env=environment(site), input="send\n", text=True,
                             capture_output=True, timeout=30)
    require(attempt.returncode != 0 and not preview("off"), "pipe enabled telemetry")
    require(interactive(site, binary), "first interactive prompt missing")
    require(not interactive(site, binary), "decline prompted again")
    require(not preview("off"), "Enter did not keep telemetry off")
    invoke("telemetry", "local")
    invoke("followup", "request", data=dict(op="record", env="test", id="private-id",
                                          version="v1", observed=1700000000,
                                          detail="PRIVATE_TEXT", evidence="private-evidence"))
    before = preview("local")
    require(before.get("followup/attempts") == 1, before)
    require("private" not in json.dumps(before).lower(), "unexpected private content")
    install(site, package)
    after = preview("local")
    require(after.get("followup/attempts") == 1, "reinstall lost local totals")
    invoke("telemetry", "disable")
    require(preview("local").get("followup/attempts") == 1, "disable lost local totals")
    invoke("telemetry", "purge")
    require(not preview("off"), "purge left counters")
    require(config.exists() and "Grace" in invoke("whoami"), "personal state lost")
    require(not preview("off"), "collection resumed after purge")
    print(f"PASS {site.name}: prompt once, default off, pipe refused, local only, reinstall, disable and purge")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--current", type=Path, default=ROOT / "target/debug/harness")
    args = parser.parse_args()
    require(not Path("/etc/harness/telemetry.json").exists(),
            "run in an unmanaged test environment")
    with tempfile.TemporaryDirectory(prefix="telemetry-install-") as folder:
        root = Path(folder).resolve()
        previous = pack(root, "previous", args.previous)
        current = pack(root, "current", args.current)
        require(previous["numbers"] < current["numbers"], "supply a strictly older release")
        exercise(root / "fresh", current)
        exercise(root / "upgrade", current, previous)


if __name__ == "__main__":
    main()
