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
    "CODEX_SANDBOX", "CODEX_SANDBOX_NETWORK_DISABLED", "GEMINI_CLI", "CURSOR_AGENT",
    "CODEX_HOME", "HAPPYCLAW_WORKSPACE_IPC", "ORCA_PANE_KEY", "OPENVIKING_API_KEY", "OPENVIKING_CLI_CONFIG_FILE",
    "VISUAL", "EDITOR",
)

_GIT_ENV = {
    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_TERMINAL_PROMPT": "0",
    "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
    "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
}


_TEMPLATE: dict = {}


def _template(make) -> Path:
    """One adopted repository with a bare remote, built once per process and copied per test."""
    if "dir" not in _TEMPLATE:
        import atexit

        base = Path(tempfile.mkdtemp(prefix="harness-template-")).resolve()
        atexit.register(shutil.rmtree, str(base), True)
        make(base)
        _TEMPLATE["dir"] = base
    return _TEMPLATE["dir"]


_CHECKOUT: dict = {}
_NOT_COPIED = {".git", "__pycache__", ".install"}  # and .harness/local, .harness/tasks: one checkout's own state


def _not_copied(directory: str, names: list) -> set:
    skipped = _NOT_COPIED & set(names)
    if Path(directory) == ROOT / ".harness":
        skipped |= {"local", "tasks"} & set(names)
    return skipped


def checkout_copy(dest: Path) -> Path:
    """This working tree as a repository of its own, with one commit, at ``dest``.

    The installer writes a receipt into the checkout it installs and clones what is
    committed in it. Installing from a copy keeps both out of the developer's
    checkout and tests the code as it is on disk, committed or not. The copy is
    made once per process and then copied, like the repository template.
    """
    if "dir" not in _CHECKOUT:
        import atexit

        base = Path(tempfile.mkdtemp(prefix="harness-checkout-")).resolve()
        atexit.register(shutil.rmtree, str(base), True)
        source = base / "harness"
        shutil.copytree(str(ROOT), str(source), symlinks=True, ignore=_not_copied)
        environ = dict(os.environ, **_GIT_ENV)
        for argv in (["init", "-q", "-b", "main"], ["add", "-A"], ["commit", "-q", "-m", "the working tree"]):
            proc = subprocess.run(["git"] + argv, cwd=str(source), env=environ, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT)
            if proc.returncode != 0:
                raise RuntimeError("git %s: %s" % (" ".join(argv), proc.stdout.decode("utf-8", "replace")))
        _CHECKOUT["dir"] = source
    shutil.copytree(str(_CHECKOUT["dir"]), str(dest), symlinks=True)
    return Path(dest)


def reset_caches() -> None:
    """Forget everything the package memoises between commands of one process."""
    config._engineer_cache.clear()
    config._problems.clear()
    config.lenient(False)
    auth._policy_cache.clear()
    paths._places.clear()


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
            # `self.human(...)` speaks through a chat bridge called "test"; a bridge counts only once the
            # human has listed it.
            config.set_value(paths.engineer_config(), "auth", "channels", ["test"])
            reset_caches()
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

    DEFAULT_VERIFY = "test -f app.txt"

    def make_repo(self, verify: str = DEFAULT_VERIFY, adopt: bool = True, remote: bool = True) -> Path:
        """A repository on ``main`` with one commit, a bare remote, and (by default) harness adopted."""
        if verify == self.DEFAULT_VERIFY and adopt and remote and not self.repo.exists():
            return self._copy_template()
        return self._build_repo(verify, adopt, remote)

    def _copy_template(self) -> Path:
        def make(base: Path) -> None:
            saved_repo, saved_tmp = self.repo, self.tmp
            self.repo, self.tmp = base / "repo", base
            try:
                self._build_repo(self.DEFAULT_VERIFY, True, True)
            finally:
                self.repo, self.tmp = saved_repo, saved_tmp

        base = _template(make)
        shutil.copytree(str(base / "repo"), str(self.repo), symlinks=True)
        shutil.copytree(str(base / "remote.git"), str(self.tmp / "remote.git"), symlinks=True)
        git_config = self.repo / ".git" / "config"
        git_config.write_text(git_config.read_text(encoding="utf-8").replace(str(base), str(self.tmp)), encoding="utf-8")
        os.chdir(str(self.repo))
        return self.repo

    def _build_repo(self, verify: str, adopt: bool, remote: bool) -> Path:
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
