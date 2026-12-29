#!/usr/bin/env python3
"""HOST-105 (#105) fixture: a scratch machine home and git checkouts driven by the real binary.

Nothing here touches the real `~/.harness`, the network, or any agent-tool settings: every
command runs in a temporary directory with its own `HOME` and `HARNESS_HOME`. Standard library
only, Python 3.9+.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")

GIT = ["git", "-c", "user.name=test", "-c", "user.email=test@example.invalid"]

# Ends what hangs, and says nothing else: how long a step takes is the machine's business, not the product's.
HANG_SECONDS = 600


def have_binary() -> bool:
    return os.path.isfile(BINARY) and os.access(BINARY, os.X_OK)


# The machine's global git config is not the experiment's: no user hooks, no submodule.recurse.
GIT_ENV = {
    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
    "HOME": "/dev/null",
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
    "GIT_TERMINAL_PROMPT": "0",
}


def git(cwd: Path, *args: str) -> str:
    env = os.environ.copy()
    env.update(GIT_ENV)
    result = subprocess.run(
        GIT + ["-C", str(cwd)] + list(args), capture_output=True, text=True, env=env
    )
    if result.returncode != 0:
        raise RuntimeError(
            "git %s failed in %s:\n%s\n%s" % (" ".join(args), cwd, result.stdout, result.stderr)
        )
    return result.stdout


class Sandbox:
    """A temporary machine home, an engineer, and repositories that carry a harness contract."""

    def __init__(self, prefix: str = "host105-"):
        self.root = Path(tempfile.mkdtemp(prefix=prefix))
        self.home = self.root / "home"
        self.user_home = self.root / "user-home"
        self.home.mkdir(parents=True)
        self.user_home.mkdir(parents=True)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.user_home),
            "HARNESS_HOME": str(self.home),
            "HARNESS_PATIENCE": "600",  # no limit on git or a lock is a claim about this machine
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
            "GIT_TERMINAL_PROMPT": "0",
        }
        self.run(["setup", "--id", "host105-test", "--name", "Host 105", "--role", "test engineer"])
        # A test channel lets the scratch human accept a contract change (`harness init --accept`).
        engineer = self.home / "engineers" / "default" / "engineer.toml"
        text = engineer.read_text(encoding="utf-8")
        if "[auth]" not in text:
            engineer.write_text(text + '\n[auth]\nchannels = ["test"]\n', encoding="utf-8")

    def close(self) -> None:
        shutil.rmtree(self.root, ignore_errors=True)

    def run(self, args, cwd=None, extra=None, check=False, timeout=HANG_SECONDS):
        env = dict(self.env)
        if extra:
            env.update(extra)
        result = subprocess.run(
            [BINARY] + list(args),
            cwd=str(cwd or self.root),
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        if check and result.returncode != 0:
            raise RuntimeError(
                "harness %s exited %d\nstdout: %s\nstderr: %s"
                % (" ".join(args), result.returncode, result.stdout, result.stderr)
            )
        return result

    def spawn(self, args, cwd=None, extra=None):
        env = dict(self.env)
        if extra:
            env.update(extra)
        # Its own session and process group, so a test can kill the producer's whole group as a
        # crash would without touching the test runner.
        return subprocess.Popen(
            [BINARY] + list(args),
            cwd=str(cwd or self.root),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )

    def repo(self, name: str, config: str, project_id: str = "", files=None) -> Path:
        """A git repository on `main` with `.harness/project.toml` written as given, committed."""
        path = self.root / "repos" / name
        path.mkdir(parents=True, exist_ok=True)
        git(path, "init", "-q", "-b", "main")
        (path / ".harness").mkdir(exist_ok=True)
        (path / ".harness" / "project.toml").write_text(config, encoding="utf-8")
        for relative, body in (files or {}).items():
            target = path / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(body, encoding="utf-8")
        git(path, "add", "-A")
        git(path, "commit", "-q", "-m", "initial")
        return path

    def commit(self, repo: Path, message: str = "work") -> None:
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", message)


def project_toml(project_id: str, verify: str, extra: str = "") -> str:
    return "[project]\nid = \"%s\"\n\n[gates]\nverify = \"%s\"\n%s" % (
        project_id,
        verify.replace('"', '\\"'),
        extra,
    )


def count_runs(counter: Path, word: str = "run") -> int:
    if not counter.exists():
        return 0
    return sum(1 for line in counter.read_text(encoding="utf-8").splitlines() if line.strip() == word)


def evidence_of(output: str) -> str:
    """The first `E-…` in a harness output line, or empty."""
    import re

    match = re.search(r"E-\d{8}-[0-9a-f]{6}", output)
    return match.group(0) if match else ""
