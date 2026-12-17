"""Shared scaffolding for the tests: a throwaway engineer home and repository per test.

Nothing here touches the real home directory. Every test gets its own
``HARNESS_HOME``, its own ``HOME``, and (when it asks) a git repository with a
bare remote, and the process environment is restored afterwards.
"""
from __future__ import annotations

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from harness import auth, cli, config, hooks, paths  # noqa: E402

LAUNCHER = ROOT / "bin" / "harness"

# Variables that would leak the developer's own setup into a test.
_SCRUB = (
    "HARNESS_HOME", "HARNESS_PROJECT", "HARNESS_SESSION", "HARNESS_HUMAN_CHANNEL", "HARNESS_DELEGATED",
    "HARNESS_DRIVEN", "HARNESS_HOOKS", "HARNESS_NOW", "HARNESS_ROLE", "HARNESS_PYTHON", "HARNESS_PYTHON_ACTIVE",
    "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_PROJECT_DIR", "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_SESSION_ID",
    "CODEX_HOME", "HAPPYCLAW_WORKSPACE_IPC", "ORCA_PANE_KEY", "OPENVIKING_API_KEY", "OPENVIKING_CLI_CONFIG_FILE",
    "VISUAL", "EDITOR",
)

_GIT_ENV = {
    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_TERMINAL_PROMPT": "0",
    "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
    "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
}


def reset_caches() -> None:
    """Forget everything the package memoises between commands of one process."""
    config._engineer_cache.clear()
    for name in ("_policy_cache",):
        cache = getattr(auth, name, None)
        if isinstance(cache, dict):
            cache.clear()


class Result:
    def __init__(self, code: int, out: str, err: str):
        self.code, self.out, self.err = code, out, err

    def __repr__(self) -> str:  # shown by failing assertions
        return "Result(code=%s)\n--- stdout\n%s\n--- stderr\n%s" % (self.code, self.out, self.err)


class Sandbox(unittest.TestCase):
    """A test with its own engineer home. ``self.tmp`` is removed afterwards."""

    engineer = True   # run `harness setup` before the test
    project = False   # create and adopt a git repository in self.repo

    def setUp(self) -> None:
        self._environ = dict(os.environ)
        self._cwd = os.getcwd()
        self.tmp = Path(tempfile.mkdtemp(prefix="harness-test-")).resolve()
        self.addCleanup(self._restore)
        for name in _SCRUB:
            os.environ.pop(name, None)
        os.environ.update(_GIT_ENV)
        os.environ["HOME"] = str(self.tmp / "home")
        os.environ["HARNESS_HOME"] = str(self.tmp / "engineer")
        (self.tmp / "home").mkdir()
        reset_caches()
        self.home = self.tmp / "engineer"
        self.repo = self.tmp / "repo"
        if self.engineer:
            self.ok("setup", "--name", "Ada", "--role", "backend engineer", "--id", "ada-test")
        if self.project:
            self.make_repo()

    def _restore(self) -> None:
        os.chdir(self._cwd)
        os.environ.clear()
        os.environ.update(self._environ)
        reset_caches()
        shutil.rmtree(str(self.tmp), ignore_errors=True)

    # --- a repository ---------------------------------------------------------------------

    def git(self, *args: str, cwd=None) -> str:
        proc = subprocess.run(["git"] + list(args), cwd=str(cwd or self.repo), stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT)
        self.assertEqual(proc.returncode, 0, proc.stdout.decode("utf-8", "replace"))
        return proc.stdout.decode("utf-8", "replace").strip()

    def make_repo(self, verify: str = "test -f app.txt", adopt: bool = True, remote: bool = True) -> Path:
        self.repo.mkdir(parents=True, exist_ok=True)
        self.git("init", "-q", "-b", "main", ".")
        (self.repo / "app.txt").write_text("hello\n", encoding="utf-8")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "initial")
        if remote:
            bare = self.tmp / "remote.git"
            self.git("init", "-q", "--bare", "-b", "main", str(bare), cwd=self.tmp)
            self.git("remote", "add", "origin", str(bare))
            self.git("push", "-q", "-u", "origin", "main")
        os.chdir(str(self.repo))
        if adopt:
            self.ok("init", "--verify", verify, "--id", "demo")
            self.commit("adopt harness")
        return self.repo

    def commit(self, message: str = "change", push: bool = True) -> str:
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        if push and self.git("remote"):
            self.git("push", "-q")
        return self.git("rev-parse", "HEAD")

    def write(self, relative: str, text: str) -> Path:
        path = self.repo / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    # --- running harness in this process ----------------------------------------------------

    def run_cli(self, *args: str, stdin: str = "", env: dict | None = None) -> Result:
        """Run one command in-process, the way the launcher would."""
        reset_caches()
        out, err = io.StringIO(), io.StringIO()
        saved_stdin, saved_env = sys.stdin, dict(os.environ)
        sys.stdin = io.StringIO(stdin)
        os.environ.update(env or {})
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                try:
                    code = cli.main([str(arg) for arg in args])
                except SystemExit as exc:  # argparse exits for --help and usage errors
                    code = exc.code if isinstance(exc.code, int) else (0 if exc.code is None else 1)
        finally:
            sys.stdin = saved_stdin
            os.environ.clear()
            os.environ.update(saved_env)
            reset_caches()
        return Result(code, out.getvalue(), err.getvalue())

    def ok(self, *args: str, **kwargs) -> Result:
        result = self.run_cli(*args, **kwargs)
        self.assertEqual(result.code, 0, "harness %s\n%r" % (" ".join(str(arg) for arg in args), result))
        return result

    def human(self, *args: str) -> Result:
        """Run a command the way the human would: through a channel harness accepts as theirs."""
        return self.run_cli(*args, env={"HARNESS_HUMAN_CHANNEL": "test"})

    def hook(self, event: str, payload: dict | None = None, agent: str = "claude", env: dict | None = None,
             raw: str | None = None) -> Result:
        """Run one hook with the JSON event an agent tool would send."""
        reset_caches()
        data = dict(payload or {})
        data.setdefault("session_id", "S1")
        data.setdefault("cwd", str(self.repo))
        out, err = io.StringIO(), io.StringIO()
        saved_env = dict(os.environ)
        os.environ.update(env or {})
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = hooks.main(event, agent, io.StringIO(json.dumps(data) if raw is None else raw))
        finally:
            os.environ.clear()
            os.environ.update(saved_env)
            reset_caches()
        return Result(code, out.getvalue(), err.getvalue())

    # --- running the real launcher ------------------------------------------------------------

    def launch(self, *args: str, stdin: str = "", cwd=None, env: dict | None = None) -> Result:
        """Run ``bin/harness`` as a separate process (slower; for what in-process cannot show)."""
        environ = dict(os.environ)
        environ.update(env or {})
        proc = subprocess.run([sys.executable, str(LAUNCHER)] + [str(arg) for arg in args], input=stdin.encode("utf-8"),
                              cwd=str(cwd or os.getcwd()), env=environ, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              timeout=120)
        return Result(proc.returncode, proc.stdout.decode("utf-8", "replace"), proc.stderr.decode("utf-8", "replace"))

    # --- small conveniences -----------------------------------------------------------------

    def project_object(self):
        reset_caches()
        return paths.require_project(self.repo)

    def new_task(self, title: str = "Add retry", *extra: str) -> str:
        """Create a task and return its id."""
        result = self.ok("task", "new", title, *extra)
        return result.out.split(" ", 1)[0]

    def at(self, moment: str):
        """Freeze harness's clock: ``with self.at("2026-01-01T00:00:00Z"): ...``."""
        return _Frozen(moment)


class _Frozen:
    def __init__(self, moment: str):
        self.moment, self.previous = moment, None

    def __enter__(self):
        self.previous = os.environ.get("HARNESS_NOW")
        os.environ["HARNESS_NOW"] = self.moment
        return self

    def __exit__(self, *exc) -> None:
        if self.previous is None:
            os.environ.pop("HARNESS_NOW", None)
        else:
            os.environ["HARNESS_NOW"] = self.previous
