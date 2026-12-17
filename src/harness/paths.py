"""Where state lives.

Two roots, on purpose:

* the **engineer home** (``$HARNESS_HOME``, default ``~/.harness``) is the
  engineer itself: identity, authority, memory, evidence. One home is one
  engineer; two machines are two engineers.
* the **project** (``<repo>/.harness``) is the work: the project contract and
  the tasks with their handoffs, shared through git like any other file.
"""
from __future__ import annotations

import os
import re
from pathlib import Path

from . import util

PROJECT_DIR = ".harness"
PROJECT_CONFIG = "project.toml"
DATA = Path(__file__).resolve().parent / "data"


def home() -> Path:
    override = os.environ.get("HARNESS_HOME")
    return Path(override).expanduser() if override else Path.home() / ".harness"


def source_root() -> Path:
    """The checkout (or installed package directory) this code runs from."""
    return Path(__file__).resolve().parents[2]


class Project:
    """A workspace: a directory that carries (or may carry) ``.harness/project.toml``."""

    def __init__(self, root: Path):
        self.root = Path(root)
        self._config = None

    # -- layout
    @property
    def dir(self) -> Path:
        return self.root / PROJECT_DIR

    @property
    def config_path(self) -> Path:
        return self.dir / PROJECT_CONFIG

    @property
    def initialized(self) -> bool:
        return self.config_path.is_file()

    @property
    def local_dir(self) -> Path:
        """Per-checkout runtime state; never committed."""
        return self.dir / "local"

    @property
    def config(self) -> dict:
        if self._config is None:
            from . import config as config_module
            self._config = config_module.load_project(self)
        return self._config

    @property
    def tasks_dir(self) -> Path:
        return self.root / self.config["state"]["dir"]

    @property
    def id(self) -> str:
        configured = self.config["project"].get("id")
        return configured or derive_project_id(self.root)

    def relative(self, path) -> str:
        """``path`` as a workspace-relative POSIX string when it is inside the workspace."""
        try:
            return Path(path).resolve().relative_to(self.root.resolve()).as_posix()
        except ValueError:
            return str(path)

    def __repr__(self) -> str:  # pragma: no cover
        return "Project(%s)" % self.root


def derive_project_id(root: Path) -> str:
    """``owner-repo`` from the origin URL, else the directory name."""
    code, url, _ = util.git(root, "config", "--get", "remote.origin.url")
    if code == 0 and url:
        match = re.search(r"[:/]([^/:]+)/([^/]+?)(?:\.git)?/?$", url)
        if match:
            return util.slugify("%s-%s" % (match.group(1), match.group(2)), 60)
    return util.slugify(Path(root).resolve().name, 60)


def find_project(cwd=None) -> Project | None:
    """The project that owns ``cwd``.

    The nearest ``.harness/project.toml`` wins, but the search never leaves the
    git repository ``cwd`` is in: a submodule is its own project. Outside any
    repository the search walks up to the filesystem root.
    """
    override = os.environ.get("HARNESS_PROJECT")
    if override:
        return Project(Path(override).expanduser())
    start = Path(cwd or os.getcwd()).resolve()
    top = util.git_toplevel(start)
    boundary = top.resolve() if top else None
    current = start
    while True:
        if (current / PROJECT_DIR / PROJECT_CONFIG).is_file():
            return Project(current)
        if boundary is not None and current == boundary:
            break
        if current.parent == current:
            break
        current = current.parent
    return Project(boundary) if boundary is not None else None


def require_project(cwd=None, initialized: bool = True) -> Project:
    project = find_project(cwd)
    if project is None:
        raise util.HarnessError("not inside a project: cd into a repository, then run `harness init`")
    if initialized and not project.initialized:
        raise util.HarnessError(
            "%s has no %s/%s yet: run `harness init` there" % (project.root, PROJECT_DIR, PROJECT_CONFIG))
    return project


# --- engineer home layout -------------------------------------------------------

def engineer_config() -> Path:
    return home() / "engineer.toml"


def policy_file() -> Path:
    return home() / "policy.toml"


def auth_state() -> Path:
    return home() / "auth.json"


def leases_file() -> Path:
    return home() / "leases.json"


def journal_dir() -> Path:
    return home() / "journal"


def memory_dir() -> Path:
    return home() / "memory"


def lessons_file() -> Path:
    return home() / "lessons.jsonl"


def evidence_dir(project_id: str) -> Path:
    return home() / "evidence" / project_id


def inbox_file(project_id: str) -> Path:
    return home() / "inbox" / (project_id + ".jsonl")


def project_state_dir(project_id: str) -> Path:
    """Engineer-side notes about a project (task index across checkouts)."""
    return home() / "projects" / project_id
