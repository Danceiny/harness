"""Creating an engineer and adopting a project.

``setup`` makes the engineer home: an identity, a policy file to tune, and the
directories that hold its memory and evidence. One home is one engineer — run it
with a different ``HARNESS_HOME`` (or on another machine) and you have another.

``init`` adopts a repository: it writes the project contract with the
verification gate it could detect, and keeps per-checkout state out of git.
"""
from __future__ import annotations

import json
import os
import re
from pathlib import Path

from . import auth, config, paths, toml_compat, util

HOME_DIRS = ("memory", "journal", "evidence", "inbox", "projects")


def setup(identity: dict, force: bool = False) -> list:
    """Create (or complete) the engineer home. Returns what was done."""
    home = paths.home()
    done = []
    if not home.is_dir():
        home.mkdir(parents=True)
        done.append("created %s" % home)
    try:
        os.chmod(home, 0o700)  # memory, messages and evidence are this user's alone
    except OSError:
        pass
    for name in HOME_DIRS:
        (home / name).mkdir(exist_ok=True)
    engineer_file = paths.engineer_config()
    if engineer_file.is_file() and not force:
        done.append("kept %s (edit it, or pass --force to rewrite it)" % engineer_file)
    else:
        merged = {"id": identity.get("id") or config.default_engineer_id(identity.get("name") or "")}
        merged["name"] = identity.get("name") or merged["id"]
        for key in ("role", "focus", "language", "bio"):
            merged[key] = identity.get(key) or ("" if key != "focus" else [])
        merged["id"] = util.slugify(merged["id"], 48)
        util.atomic_write(engineer_file, config.engineer_toml(merged), mode=0o600)
        done.append("wrote %s" % engineer_file)
    policy_file = paths.policy_file()
    if not policy_file.is_file():
        util.atomic_write(policy_file, auth.POLICY_TEMPLATE, mode=0o600)
        done.append("wrote %s (the authorization policy; everything in it is optional)" % policy_file)
    config.load_engineer(refresh=True)
    return done


# --- finding the project's own verification command ----------------------------------------

# `name: deps`, `a b: deps` and `name:: deps` are rules; `name := x`, `name ::= x` and `name :::= x` are variables.
_MAKE_RULE = re.compile(r"(?m)^([A-Za-z0-9][A-Za-z0-9_./-]*(?:[ \t]+[A-Za-z0-9][A-Za-z0-9_./-]*)*)[ \t]*:{1,2}(?![:=])")


def _make_targets(root: Path) -> list:
    for name in ("GNUmakefile", "makefile", "Makefile"):  # the order make itself looks in
        path = root / name
        if path.is_file():
            try:
                text = path.read_text(encoding="utf-8", errors="replace")
            except OSError:
                return []
            return [target for group in _MAKE_RULE.findall(text) for target in group.split()]
    return []


def _node_command(root: Path) -> tuple:
    path = root / "package.json"
    if not path.is_file():
        return "", ""
    try:
        scripts = (json.loads(path.read_text(encoding="utf-8")) or {}).get("scripts") or {}
    except (OSError, ValueError):
        return "", ""
    runner = "npm"
    for lockfile, name in (("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lockb", "bun"), ("bun.lock", "bun")):
        if (root / lockfile).is_file():
            runner = name
            break
    for script in ("verify", "check", "test"):
        body = str(scripts.get(script) or "")
        if body and "no test specified" not in body:
            return "%s run %s" % (runner, script), "the `%s` script in package.json" % script
    return "", ""


def detect_gate(root: Path) -> tuple:
    """(command, why) — the one command that says this tree is good, as far as the files tell."""
    root = Path(root)
    targets = _make_targets(root)
    for target in ("verify", "check", "test", "ci"):
        if target in targets:
            return "make %s" % target, "Detected: the `%s` target in the Makefile." % target
    command, why = _node_command(root)
    if command:
        return command, "Detected: %s." % why
    if (root / "Cargo.toml").is_file():
        return "cargo test", "Detected: Cargo.toml."
    if (root / "go.mod").is_file():
        return "go test ./...", "Detected: go.mod."
    if any((root / name).is_file() for name in ("pytest.ini", "tox.ini", "conftest.py")):
        return "python3 -m pytest -q", "Detected: pytest configuration."
    pyproject = root / "pyproject.toml"
    if pyproject.is_file():
        try:
            text = pyproject.read_text(encoding="utf-8", errors="replace")
        except OSError:
            text = ""
        if "pytest" in text:
            return "python3 -m pytest -q", "Detected: pytest in pyproject.toml."
        if (root / "tests").is_dir():
            return "python3 -m unittest discover -s tests", "Detected: pyproject.toml and a tests/ directory."
    if (root / "pom.xml").is_file():
        return "mvn -q test", "Detected: pom.xml."
    if (root / "gradlew").is_file():
        return "./gradlew test", "Detected: the Gradle wrapper."
    if any((root / name).is_file() for name in ("build.gradle", "build.gradle.kts")):
        return "gradle test", "Detected: a Gradle build."
    return "", ("Nothing detected: set `verify` under `[gates]` in `.harness/project.toml`, or tasks close "
                "without a verification run.")


def init(root: Path, verify: str = "", name: str = "", project_id: str = "", local_state: bool = False,
         force: bool = False) -> list:
    """Adopt a repository. Returns what was done."""
    project = paths.Project(Path(root))
    done = []
    if paths.holds_engineer_home(project.root):
        # Typically `cd ~ && harness init`: the project files would land among the engineer's own.
        raise util.HarnessError("%s is the engineer home (identity, policy, memory), not a project: cd into a "
                                "repository and run `harness init` there" % project.dir)
    if project.config_path.is_file() and not force:
        raise util.HarnessError("%s already exists (edit it, or pass --force to rewrite it)"
                                % project.relative(project.config_path))
    if verify:
        command, reason = verify, "Set by `harness init --verify`."
    else:
        command, reason = detect_gate(project.root)
    identifier = util.slugify(project_id, 60) if project_id else paths.derive_project_id(project.root)
    display = name or project.root.resolve().name
    util.atomic_write(project.config_path, config.project_toml(identifier, display, command, reason))
    done.append("wrote %s" % project.relative(project.config_path))
    done.append("verification gate: %s" % (("`%s` — %s" % (command, reason)) if command else reason))

    ignore = project.dir / ".gitignore"
    wanted = ["local/"] + (["tasks/"] if local_state else [])
    existing = ignore.read_text(encoding="utf-8").splitlines() if ignore.is_file() else []
    missing = [line for line in wanted if line not in existing]
    if missing or not ignore.is_file():
        header = [] if existing else ["# Per-checkout runtime state is never committed."]
        util.atomic_write(ignore, "\n".join(header + existing + missing) + "\n")
        done.append("wrote %s" % project.relative(ignore))
    done.append("task records and handoffs live in %s and are %s" % (
        project.config["state"]["dir"],
        "local to this checkout" if local_state else "committed with the code, so any agent or machine can continue"))
    return done


def describe_project(project) -> dict:
    """The project contract as a person would want it summarised."""
    cfg = project.config
    return {
        "id": project.id,
        "root": str(project.root),
        "verify": cfg["gates"].get("verify") or "",
        "state_dir": cfg["state"]["dir"],
        "dod_items": [str(item.get("id")) for item in cfg["dod"].get("item") or []],
        "dod_disabled": list(cfg["dod"].get("disable") or []),
        "tools": sorted((cfg.get("tools") or {}).keys()),
        "rules": [str(rule.get("id")) for rule in cfg["auth"].get("rule") or []],
    }


def render_table(values: dict, header: str) -> str:
    """A TOML table for a human to paste (used by commands that print suggested config)."""
    return toml_compat.format_table(header, values)
