"""Measure an isolated macOS app with its real CLI. Run on a logged-in desktop."""
import argparse
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time


def run(app, root, timeout):
    log = root / "metrics.log"
    env = dict(HOME=str(root), HARNESS_HOME=str(root / ".harness"),
               PATH="/usr/bin:/bin:/usr/sbin:/sbin", HARNESS_UPDATE="off",
               TMPDIR=os.environ.get("TMPDIR", "/tmp"))
    stages = {}
    with log.open("w") as stream:
        start = time.monotonic()
        proc = subprocess.Popen([str(app / "Contents/MacOS/harness-desktop")],
                                cwd=root, env=env, stdout=stream, stderr=stream)
        try:
            while proc.poll() is None and time.monotonic() - start < timeout:
                for key, ms in re.findall(r"harness.startup stage=(\w+) elapsed_ms=(\d+)", log.read_text(errors="replace")):
                    stages.setdefault(key, int(ms))
                if "interactive" in stages and "handoff" in stages:
                    stages["spawn_to_ready_ms"] = round((time.monotonic()-start)*1000)
                    break
                time.sleep(.025)
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)
    return dict(pid=proc.pid, stages=stages, ok="spawn_to_ready_ms" in stages)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--timeout", type=int, default=90)
    args = parser.parse_args()
    app = args.app.resolve()
    if not (app / "Contents/MacOS/harness").is_file() or args.runs < 1:
        parser.error("Supply a complete macOS app and at least one warm launch")
    with tempfile.TemporaryDirectory(prefix="desktop-startup-") as tmp:
        root = Path(tmp)
        home = root / ".harness/engineers/default"
        home.mkdir(parents=True)
        (home / "engineer.toml").write_text('[engineer]\nid="bench"\nname="Benchmark"\n')
        trials = []
        for i in range(args.runs + 1):
            warm = (home / "desktop-summary-v1.json").exists()
            row = run(app, root, args.timeout)
            print(json.dumps(dict(index=i, cached=warm, **row)), flush=True)
            trials.append(row)
        for key in ("skeleton", "cached_counts", "window_shown", "handoff", "snapshot", "interactive", "spawn_to_ready_ms"):
            values = sorted(r["stages"][key] for r in trials[1:] if key in r["stages"])
            if values:
                print(json.dumps(dict(metric=key, n=len(values), p50=values[math.ceil(len(values)*.5)-1],
                                      p95=values[math.ceil(len(values)*.95)-1])))
        if not all(r["ok"] for r in trials):
            raise SystemExit("Incomplete startup, inspect missing stages above")


if __name__ == "__main__":
    main()
