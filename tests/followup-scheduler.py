"""Exercise a generated macOS login-domain job in an isolated temporary home.

Usage: python3 tests/followup-scheduler.py [path/to/harness] [--static]
Requires a GUI login for the live test. No installation or login item is
created. The Linux timer is checked statically, not run. No machine reboot.
"""
import argparse
import configparser
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def run(*cmd, cwd, env, data=None, check=True):
    return subprocess.run(cmd, cwd=cwd, env=env, input=data or "", text=True,
                          capture_output=True, timeout=30, check=check)


def wait_for(description, predicate, timeout):
    deadline = time.monotonic() + timeout
    while not predicate():
        if time.monotonic() >= deadline:
            raise RuntimeError("Timed out waiting for " + description)
        time.sleep(0.5)


def check_units(schedule, home, project, binary):
    parser = configparser.ConfigParser(interpolation=None)
    parser.read_string(schedule["service"] + "\n" + schedule["timer"])
    assert parser["Service"]["Type"] == "oneshot"
    assert parser["Service"]["WorkingDirectory"] == str(project).replace("%", "%%")
    assert str(binary).replace("%", "%%") in parser["Service"]["ExecStart"]
    assert parser["Service"]["ExecStart"].endswith(" followup tick")
    assert str(home).replace("%", "%%") in parser["Service"]["Environment"]
    assert parser["Timer"]["Unit"] == schedule["label"] + ".service"
    assert parser["Timer"]["OnUnitInactiveSec"] == "60s"
    assert parser["Timer"]["OnStartupSec"] == "5s"
    assert parser["Install"]["WantedBy"] == "timers.target"
    print("systemd user service and timer fields verified (static only)")


def exercise(tmp, binary, static):
    project = tmp / "project & space"
    project.mkdir()
    private = tmp / "private"
    env = dict(HOME=str(tmp), HARNESS_HOME=str(private), PATH=os.defpath,
               TMPDIR=str(tmp), HARNESS_ENGINEER="")
    cwd = dict(cwd=project, env=env)
    run(binary, "init", "--id", "demo", "--name", "Demo", **cwd)

    def request(op, **fields):
        result = run(binary, "followup", "request", **cwd,
                     data=json.dumps(dict(op="worker." + op, **fields)))
        return json.loads(result.stdout)

    schedule = request("schedule")
    check_units(schedule, private, project, binary)
    label = schedule["label"]
    assert re.fullmatch(r"org\.harness\.followup\.[0-9a-f]{20}", label)
    job = plistlib.loads(schedule["plist"].encode())
    assert job["Label"] == label
    assert job["WorkingDirectory"] == str(project)
    assert job["ProgramArguments"] == [str(binary), "followup", "tick"]
    assert job["RunAtLoad"] and job["StartInterval"] == 60
    variables = job["EnvironmentVariables"]
    assert variables["HARNESS_HOME"] == str(private)
    assert variables["HARNESS_ENGINEER"] == ""
    scope = variables["HARNESS_FOLLOWUP_SCOPE"]
    assert label.endswith("." + scope)
    print("plist identity, working directory, executable and cadence verified")
    if static:
        return

    node = shutil.which("node")
    if not node:
        raise RuntimeError("Node.js is required for the local example adapter")
    node_path = str(Path(node).resolve().parent) + os.pathsep + os.defpath
    # The temporary job inherits neither a real home nor the shell's agent settings.
    variables.update(HOME=str(tmp), TMPDIR=str(tmp), PATH=node_path)
    job["StandardOutPath"] = str(tmp / "stdout")
    job["StandardErrorPath"] = str(tmp / "stderr")
    plist = tmp / (label + ".plist")
    plist.write_bytes(plistlib.dumps(job))
    run("/usr/bin/plutil", "-lint", plist, **cwd)

    route = dict(host="local", session="A", question="q", revision=1, source="check")
    initial = request("enqueue", **route)
    assert not initial["started"] and initial["state"] == "pending"
    replay = request("enqueue", **route)
    assert replay["duplicate"] and replay["id"] == initial["id"] and not replay["started"]
    queue = private / "engineers/default/projects/demo/followup"
    adapter = queue / "adapter"
    shutil.copy(ROOT / "examples/followup-local.cjs", adapter)
    adapter.chmod(0o700)
    observation = dict(**route, allow=True, major=False, text="Two blockers remain.")
    (queue / "observations.json").write_text(json.dumps([observation]))

    def state():
        records = json.loads((queue / "outbox.json").read_text())
        assert len(records) == 1 and records[0]["id"] == initial["id"]
        return records[0]["state"]

    # A stale timer must not consume another engineer's pending queue.
    other_env = dict(env, HARNESS_HOME=str(tmp / "other"))
    other = run(binary, "followup", "request", cwd=project, env=other_env,
                data=json.dumps(dict(op="worker.schedule")))
    foreign = json.loads(other.stdout)["label"].split(".")[-1]
    assert foreign != scope
    rejected = run(binary, "followup", "tick", cwd=project,
                   env=dict(env, HARNESS_FOLLOWUP_SCOPE=foreign), check=False)
    assert rejected.returncode != 0
    assert "scheduler project or engineer changed" in rejected.stderr + rejected.stdout
    assert state() == "pending" and not list(queue.glob("message-*"))
    print("Pending job survived duplicate enqueue and rejected foreign identity")

    domain = "gui/" + str(os.getuid())
    target = domain + "/" + label

    def ctl(*args):
        return run("/bin/launchctl", *args, **cwd, check=False)

    def registered():
        return ctl("print", target).returncode == 0

    if registered():
        raise RuntimeError("Refusing to touch a pre-existing job")
    print("Bootstrapping temporary job", target)
    try:
        loaded = ctl("bootstrap", domain, str(plist))
        if loaded.returncode:
            raise RuntimeError(loaded.stderr)
        wait_for("RunAtLoad to recover pending delivery", lambda: state() == "accepted", 65)
        assert len(list(queue.glob("message-*"))) == 1
        def read(session):
            return run(node, adapter, "--read", session, **cwd).stdout
        assert read("B") == ""
        assert json.loads(read("A"))["text"] == observation["text"]
        assert read("A") == ""
        print("RunAtLoad recovered the original message once, only in A")
        # No foreground tick or scheduler kickstart here. Allow an actual interval.
        wait_for("automatic receipt reconciliation", lambda: state() == "shown", 135)
        assert read("A") == "" and len(list(queue.glob("message-*"))) == 1
        print("StartInterval reconciled shown without redelivery")
    finally:
        if registered():
            unloaded = ctl("bootout", target)
            if unloaded.returncode and registered():
                raise RuntimeError("Could not unload " + target + ": " + unloaded.stderr)
            wait_for("temporary job removal", lambda: not registered(), 15)
            print("Unloaded and confirmed absence of", target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="?", default=ROOT / "target/debug/harness")
    parser.add_argument("--static", action="store_true")
    args = parser.parse_args()
    if sys.platform != "darwin" and not args.static:
        parser.error("Use --static outside macOS")
    def stop(signum, frame):
        raise SystemExit(128 + signum)
    signal.signal(signal.SIGTERM, stop)
    with tempfile.TemporaryDirectory(prefix="followup-scheduler-") as temp:
        exercise(Path(temp).resolve(), args.binary.resolve(), args.static)
