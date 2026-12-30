#!/usr/bin/env python3
"""Replay two saved responses and check the grader in an isolated home."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
PLAN = ROOT / "plan.json"
DOC = ROOT / "thread.txt"
CONTROLS = ROOT / "controls.json"
VERIFIER = ROOT / "demo.py"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fingerprint(verifier):
    return ":".join(digest(path) for path in (PLAN, CONTROLS, verifier))


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def replay(cli, scratch):
    env = {
        "HOME": str(scratch),
        "HARNESS_HOME": str(scratch / "home"),
        "HARNESS_HOUSEKEEPING": "off",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
        "PATH": os.environ["PATH"],
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUTF8": "1",
    }
    pin = (ROOT / "pin.txt").read_text(encoding="utf-8").strip()
    require(pin == fingerprint(VERIFIER), "The saved plan, controls or demo changed")
    require(os.access(VERIFIER, os.X_OK), "Make demo.py executable before replay")

    def invoke(command, document, *args, error=None):
        result = subprocess.run(
            [cli, "dod", command, "--file", document, "--plan", PLAN, *args],
            cwd=scratch, env=env, capture_output=True, text=True, timeout=360,
        )
        if error is not None:
            require(result.returncode == 1 and error in result.stderr + result.stdout,
                    f"Expected rejection for {error!r}, got {result}")
            return
        require(result.returncode == 0, f"{command} failed: {result.stderr} {result.stdout}")
        return json.loads(result.stdout)

    def trial(answers, document=DOC, verifier=VERIFIER, key=pin, error=None):
        return invoke("trial", document, "--controls", CONTROLS, "--answers", answers,
                      "--verifier", verifier, "--pin", key, error=error)

    packet = invoke("packet", DOC)
    expected = [{"id": q["id"], "status": "correct"} for q in packet["probes"]]
    require(len(expected) == 7, "Expected seven predictions")
    for name in ("one", "two"):
        answers = ROOT / "answers" / (name + ".json")
        score = trial(answers)
        require(score["packet"] == packet["packet"] and score["file_sha256"] == digest(DOC)
                and score["response_sha256"] == digest(answers) and score["pin"] == pin,
                f"Reader {name} returned a mismatched receipt")
        require(score["passed"] is True and score["action"] == "reproduced"
                and score["correct"] == score["total"] == 7 and score["probes"] == expected,
                f"Reader {name} did not meet both criteria: {score}")
        print(f"Reader {name}    7/7    reproduced", flush=True)

    edited = scratch / "edited.txt"
    edited.write_bytes(DOC.read_bytes() + b" ")
    trial(answers, edited, error="another packet")
    print("One extra byte    stale answer rejected", flush=True)

    permissive = scratch / "always-pass"
    permissive.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    permissive.chmod(0o700)
    trial(answers, verifier=permissive, error="differs from the precommitted pin")
    print("Verifier swap     rejected before scoring", flush=True)
    trial(answers, verifier=permissive, key=fingerprint(permissive), error="failed calibration")
    print("Pinned yes-man    failed the negative control", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 verify.py PATH_TO_HARNESS")
    try:
        with tempfile.TemporaryDirectory() as tmp:
            replay(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    except (OSError, subprocess.SubprocessError, ValueError, RuntimeError, KeyError) as exc:
        sys.exit(f"Replay failed: {exc}")
