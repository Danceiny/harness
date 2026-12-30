#!/usr/bin/env python3
"""Exercise five local features in a fresh project. No agent credentials or network."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def exercise(binary):
    exe = binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="feature-defaults-") as scratch:
        root = Path(scratch).resolve()
        repo, machine, user = root / "demo", root / "machine", root / "user"
        for directory in (repo, machine, user, root / "tmp"):
            directory.mkdir(mode=0o700)
        env = dict(PATH=os.environ["PATH"], HOME=str(user), HARNESS_HOME=str(machine),
                   HARNESS_UPDATE="off", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                   LANG="en_US.UTF-8", TMPDIR=str(root / "tmp"), CLAUDECODE="1")

        def cli(*args, data=""):
            return subprocess.check_output([exe, *args], env=env, cwd=repo, input=data,
                                           text=True, timeout=60)

        def hook(action, **props):
            payload = dict(session_id="T1", cwd=str(repo), **props)
            return cli("hook", action, "--agent", "claude", data=json.dumps(payload))

        subprocess.check_call(["git", "init", "-q", "-b", "main"], cwd=repo, env=env)
        cli("setup", "--name", "test")
        cli("init", "--verify", "true", "--id", "demo")
        transcript = root / "transcript.jsonl"
        body = b'{"role":"user","content":"check the original"}\n' * 200
        transcript.write_bytes(body)
        hook("session-start", source="startup", transcript_path=str(transcript))
        guidance = "harness playbook planning" in cli("brief")
        hook("prompt", message_id="q1", prompt="What about the first request?")
        cli("inbox", "triage", "M-1", "--kind", "feedback", "--scope", "personal",
            "--note", "Check the first request")
        candidate = "Check the first request" in cli("memory", "candidates")
        hook("pre-tool", tool_name="Bash", tool_input={"command": "git status --short"})
        audit = "git status" in cli("auth", "audit", "--json")
        hook("session-end", reason="exit")

        saved, = [p for p in machine.rglob("T1.jsonl*") if p.parent.name == "sessions"]
        compressed = saved.suffix == ".gz"
        raw = saved.read_bytes()
        assert (gzip.decompress(raw) if compressed else raw) == body
        assert transcript.read_bytes() == body
        # A hook writes the outbox synchronously. Only the background worker may drain it here.
        archive = machine / "engineers/default/distillation/local"
        if archive.is_dir():
            deadline = time.monotonic() + 60
            while True:
                status = json.loads(cli("distill", "--status"))
                if status.get("questions") == 1 and status["pending"] == 0:
                    break
                assert time.monotonic() < deadline, status
                time.sleep(0.1)
        checks = dict(planning=guidance, feedback=candidate, audit=audit, compression=compressed,
                      question_archive=any(archive.glob("*/records/*.box")))
        print(json.dumps(dict(version=cli("version").strip(), binary=hashlib.sha256(exe.read_bytes()).hexdigest(),
                              features=checks, active=sum(checks.values()), original_bytes=len(body),
                              snapshot_bytes=len(raw))), flush=True)
        return checks


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, help="also measure an older binary in a separate home")
    parser.add_argument("--after", type=Path, default=Path("target/debug/harness"))
    args = parser.parse_args()
    if args.before:
        exercise(args.before)
    active = exercise(args.after)
    assert all(active.values()), active
