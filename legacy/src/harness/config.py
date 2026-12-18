"""Configuration: built-in defaults, overlaid by the engineer's and the project's files.

Everything a person may want to tune is a key in one of two TOML files:

* ``$HARNESS_HOME/engineer.toml`` — who this engineer is and how it works.
* ``<repo>/.harness/project.toml`` — what "verified" and "done" mean here.

A project file can make this engineer stricter but never more permissive: it is
content from a repository, and opening a repository must not grant authority.
"""
from __future__ import annotations

import copy
import getpass
import os
import re
import socket

from . import paths, toml_compat, util

# Model tiers and roles. Names are aliases the agent CLI resolves; pin exact
# model ids in engineer.toml when you need to.
ENGINEER_DEFAULTS = {
    "engineer": {
        "id": "",
        "name": "",
        "role": "fullstack",
        "focus": [],
        "level": "",
        "language": "",
        "bio": "",
    },
    "tiers": {
        "flagship": {"agent": "claude", "model": "opus"},
        "flash": {"agent": "claude", "model": "haiku"},
    },
    "roles": {
        "architect": "flagship",
        "planner": "flagship",
        "reviewer": "flagship",
        "debugger": "flagship",
        "coder": "flash",
        "tester": "flash",
        "runner": "flash",
        "scribe": "flash",
    },
    "runners": {
        "claude": {
            "command": ["claude", "-p", "{prompt}", "--model", "{model}"],
            "extra": [],
        },
        "codex": {
            "command": ["codex", "exec", "-m", "{model}", "-s", "workspace-write", "{prompt}"],
            "extra": [],
        },
    },
    "notify": {"command": "", "timeout_seconds": 15},
    "retention": {"evidence_days": 90},
    "auth": {
        "auto_after": 3, "request_ttl_hours": 24, "approval_ttl_hours": 4, "native_prompt": "auto",
        # Chat bridges allowed to relay the human's decisions (HARNESS_HUMAN_CHANNEL=<name>). None by default.
        "channels": [],
        # `approve R-...` typed in the agent's chat counts as the human's answer.
        "chat_approval": True,
        # Branches a force-push or a delete must be approved for; the remote's default branch always is.
        "protected_branches": ["main", "master", "trunk", "develop", "release", "release/*", "release-*", "prod",
                               "production"],
    },
    "stop": {
        "enforce": True,
        # The way out of a wall the agent cannot get past: after this many refusals the task is marked
        # stalled, the human is told, and the session may stop.
        "max_blocks_without_progress": 3, "max_blocks_same_gaps": 10,
        # With nothing in hand and tasks waiting, a stop is refused once with the next task named.
        "advance_queue": True,
    },
    "memory": {
        "backend": "auto",
        "recall_in_brief": True,
        "recall_limit": 3,
        "openviking": {"url": "", "api_key_env": "OPENVIKING_API_KEY", "config_file": "", "timeout_seconds": 4},
    },
    "loopx": {"mirror": True},
    "inbox": {"require_triage": True, "max_chars": 4000},
    "report": {
        "enforce_on_stop": True,
        "lint_over_chars": 800,
        "lead_max_chars": 240,
        "max_chars": 6000,
        "max_highlights": 7,
    },
    "brief": {"max_chars": 1500},
    "run": {"max_iterations": 6, "time_limit": "2h"},
}

EVIDENCE_FLOOR_DAYS = 90  # verification trails are kept at least three months

PROJECT_DEFAULTS = {
    "project": {"id": "", "name": "", "base": ""},
    "gates": {"verify": "", "timeout_minutes": 30},
    "dod": {"disable": [], "item": []},
    "tools": {},
    "auth": {"rule": [], "protected_branches": []},
    "state": {"dir": ".harness/tasks"},
    "sync": {"auto_commit": True, "auto_push": True,
             "message": "chore(harness): {action} {task} — {summary}"},
}


def deep_merge(base: dict, overlay: dict) -> dict:
    out = copy.deepcopy(base)
    for key, value in (overlay or {}).items():
        if isinstance(value, dict) and isinstance(out.get(key), dict):
            out[key] = deep_merge(out[key], value)
        else:
            out[key] = copy.deepcopy(value)
    return out


def default_engineer_id(name: str = "") -> str:
    """``<name or login>-<host>``: two engineers on one machine, or one name on two machines, stay apart."""
    who = ""
    if name.strip():
        # A short name ("Li", "Bo") is still a name; only one with no Latin letters gets a digest.
        latin = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")[:24].rstrip("-")
        who = latin if len(latin) >= 2 or (latin and name.isascii()) else util.slugify(name, 24)
    if not who:
        try:
            who = getpass.getuser()
        except Exception:  # pragma: no cover - no login name available
            who = "engineer"
    host = socket.gethostname().split(".")[0] or "host"
    return util.slugify("%s-%s" % (who, host), 48)


_engineer_cache: dict = {}
_lenient = False
_problems: dict = {}


def lenient(on: bool) -> bool:
    """Hooks read engineer.toml leniently: a broken file means the defaults and a `problem()`, not a dead gate.

    Returns the previous setting. Whatever was loaded under the other setting is forgotten.
    """
    global _lenient
    previous, _lenient = _lenient, bool(on)
    if previous != _lenient:
        _engineer_cache.clear()
    return previous


def problem() -> str:
    """Why engineer.toml could not be read the last time it was loaded leniently, or ''."""
    load_engineer()
    return _problems.get(str(paths.engineer_config()), "")


def load_engineer(refresh: bool = False) -> dict:
    path = paths.engineer_config()
    key = str(path)
    if not refresh and key in _engineer_cache:
        return _engineer_cache[key]
    raw = {}
    _problems.pop(key, None)
    if path.is_file():
        try:
            raw = toml_compat.load(path)
            if any(not isinstance(raw.get(name, {}), dict) for name in ENGINEER_DEFAULTS):
                raise toml_compat.TomlError("a settings table is written as a plain value")
        except (toml_compat.TomlError, OSError) as exc:
            if not _lenient:
                raise util.HarnessError("%s: %s" % (path, exc)) from None
            raw, _problems[key] = {}, "%s: %s" % (path, exc)
    merged = deep_merge(ENGINEER_DEFAULTS, raw)
    engineer = merged["engineer"]
    if not engineer.get("id"):
        engineer["id"] = default_engineer_id(str(engineer.get("name") or ""))
    if not engineer.get("name"):
        engineer["name"] = engineer["id"]
    retention = merged["retention"]
    try:
        days = int(retention.get("evidence_days", EVIDENCE_FLOOR_DAYS))
    except (TypeError, ValueError):
        days = EVIDENCE_FLOOR_DAYS
    retention["evidence_days"] = max(days, EVIDENCE_FLOOR_DAYS)
    _engineer_cache[key] = merged
    return merged


def engineer_exists() -> bool:
    return paths.engineer_config().is_file()


def load_project(project) -> dict:
    raw = {}
    if project.config_path.is_file():
        try:
            raw = toml_compat.load(project.config_path)
            if any(not isinstance(raw.get(name, {}), dict) for name in PROJECT_DEFAULTS):
                raise toml_compat.TomlError("a settings table is written as a plain value")
        except (toml_compat.TomlError, OSError) as exc:
            raise util.HarnessError("%s: %s" % (project.config_path, exc)) from None
    merged = deep_merge(PROJECT_DEFAULTS, raw)
    state_dir = str(merged["state"].get("dir") or ".harness/tasks")
    # State must stay inside the workspace: a handoff is only portable if its
    # location is.
    if os.path.isabs(state_dir) or ".." in state_dir.replace("\\", "/").split("/"):
        raise util.HarnessError("%s: [state] dir must be a path inside the workspace" % project.config_path)
    merged["state"]["dir"] = state_dir.strip("/")
    return merged


_TABLE_HEADER = re.compile(r"\s*(\[\[?)\s*([^\[\]#]*?)\s*\]\]?\s*(?:#.*)?$")


def _statement_starts(lines: list) -> list:
    """For each line: does a new statement start here (True), or is it inside a multi-line value (False)?

    Enough of TOML to tell: strings in all four forms, comments, and the brackets
    of arrays and inline tables. A ``[`` at the start of a statement is a table
    header; anywhere inside a value it is an array.
    """
    starts, depth, string = [], 0, ""
    for line in lines:
        starts.append(depth == 0 and not string)
        index = 0
        if starts[-1] and line.lstrip().startswith("["):
            continue  # a table header: its brackets open nothing
        while index < len(line):
            char = line[index]
            if string:
                if len(string) == 3:
                    if line.startswith(string, index):
                        index += 3
                        string = ""
                        continue
                    if string[0] == '"' and char == "\\":
                        index += 1
                elif char == "\\" and string == '"':
                    index += 1
                elif char == string:
                    string = ""
            elif char in "\"'":
                string = char * 3 if line.startswith(char * 3, index) else char
                index += len(string) - 1
            elif char == "#":
                break
            elif char in "[{":
                depth += 1
            elif char in "]}":
                depth = max(0, depth - 1)
            index += 1
        if len(string) == 1:
            string = ""  # a one-line string cannot run on: the file is broken there, do not make it worse
    return starts


def set_value(path, table: str, key: str, value) -> None:
    """Set ``key`` in ``[table]`` of a TOML file, keeping every other line as the human wrote it.

    The result is parsed before it is written: a file harness cannot edit safely
    is left exactly as it was, and the human is told what to add by hand.
    """
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        text = ""
    lines = text.split("\n")
    starts = _statement_starts(lines)
    line = "%s = %s" % (toml_compat.format_key(key), toml_compat.format_value(value))

    def header_of(index: int) -> str:
        """The table a header line opens ('' when the line is not a plain ``[table]`` header)."""
        match = _TABLE_HEADER.match(lines[index]) if starts[index] else None
        if not match:
            return ""
        return ("[[%s]]" if match.group(1) == "[[" else "%s") % re.sub(r"\s*\.\s*", ".", match.group(2))

    start = next((index for index in range(len(lines)) if header_of(index) == table), None)
    if start is None:
        prefix = text.rstrip("\n")
        updated = (prefix + "\n\n" if prefix else "") + "[%s]\n" % table + line + "\n"
    else:
        end = next((index for index in range(start + 1, len(lines))
                    if starts[index] and lines[index].lstrip().startswith("[")), len(lines))
        pattern = re.compile(r"\s*(?:%s|\"%s\"|'%s')\s*=" % ((re.escape(key),) * 3))
        for index in range(start + 1, end):
            if starts[index] and pattern.match(lines[index]):
                stop = index + 1
                while stop < end and not starts[stop]:  # the rest of a value written over several lines
                    stop += 1
                lines[index:stop] = [line]
                break
        else:
            insert_at = end
            while insert_at > start + 1 and not lines[insert_at - 1].strip():
                insert_at -= 1
            lines.insert(insert_at, line)
        updated = "\n".join(lines)

    by_hand = "add `%s` under `[%s]` by hand" % (line, table)
    try:
        parsed = toml_compat.loads(updated)
    except toml_compat.TomlError as exc:
        raise util.HarnessError("%s: could not set [%s] %s without breaking the file (%s); it is unchanged — %s"
                                % (path, table, key, exc, by_hand)) from None
    found = parsed
    for part in table.split(".") + [key]:
        found = found.get(part) if isinstance(found, dict) else None
    if found != value or isinstance(found, bool) != isinstance(value, bool):
        raise util.HarnessError("%s: could not set [%s] %s; the file is unchanged — %s" % (path, table, key, by_hand))
    util.atomic_write(path, updated, mode=0o600)
    _engineer_cache.clear()


# --- file templates ---------------------------------------------------------------

def engineer_toml(identity: dict) -> str:
    focus = identity.get("focus") or []
    lines = [
        "# Who this engineer is. One harness home is one engineer.",
        "# Edit freely; `harness whoami` shows the result, `harness doctor` checks it.",
        "",
        "[engineer]",
        "id = %s" % toml_compat.format_value(identity["id"]),
        "name = %s" % toml_compat.format_value(identity["name"]),
        "# backend, frontend, fullstack, sre, qa, data, mobile, architect ... any role you can name",
        "role = %s" % toml_compat.format_value(identity.get("role") or "fullstack"),
        "# what this engineer is strongest at",
        "focus = %s" % toml_compat.format_value(list(focus)),
        "# language for reports to people; empty follows the person",
        "language = %s" % toml_compat.format_value(identity.get("language") or ""),
        "# one line on how this engineer works",
        "bio = %s" % toml_compat.format_value(identity.get("bio") or ""),
        "",
        "# Model tiers: the flagship thinks (design, review, hard debugging); the flash",
        "# tier does (most execution). `harness route <role>` resolves a role to a tier.",
        "[tiers.flagship]",
        'agent = "claude"',
        'model = "opus"',
        "",
        "[tiers.flash]",
        'agent = "claude"',
        'model = "haiku"',
        "",
        "# How to reach the human when the engineer is not in a foreground chat:",
        "# the command receives one JSON event on stdin (see docs/configuration.md).",
        "[notify]",
        'command = ""',
        "",
        "# Verification evidence is kept at least 90 days; raise it if you need more.",
        "[retention]",
        "evidence_days = 90",
        "",
        "# Long-term memory: the files under memory/ always; an OpenViking server too when",
        "# one is configured (backend = \"auto\" finds the `ov` CLI's config by itself).",
        "[memory]",
        "# auto | files | openviking",
        'backend = "auto"',
        "",
        "# Headless runners used by `harness delegate` and `harness drive`. The defaults start",
        "# Claude Code and Codex in their own safe modes; add flags you have decided on, e.g.",
        '# [runners.claude]',
        '# extra = ["--permission-mode", "acceptEdits"]',
        "",
    ]
    return "\n".join(lines)


def project_toml(project_id: str, name: str, verify: str, verify_reason: str) -> str:
    verify_line = "verify = %s" % toml_compat.format_value(verify)
    lines = [
        "# The project contract: what \"verified\" and \"done\" mean in this repository.",
        "# Loaded by every engineer that works here; it can make an engineer stricter,",
        "# never more permissive. An engineer remembers the contract it accepted: an edit",
        "# that loosens it (another verify command, a check removed or switched off) is",
        "# not in force until the human approves it.",
        "",
        "[project]",
        "id = %s" % toml_compat.format_value(project_id),
        "name = %s" % toml_compat.format_value(name),
        "",
        "[gates]",
        "# The one command that says this tree is good. " + verify_reason,
        verify_line,
        "timeout_minutes = 30",
        "",
        "# Extra Definition-of-Done items for every task in this repository.",
        "# `when` limits an item to changes that touch matching paths.",
        "# [[dod.item]]",
        '# id = "api-tests"',
        '# text = "Backend API tests pass"',
        '# run = "make test-api"',
        '# when = ["api/**", "server/**"]',
        "",
        "# The project's operations, one discoverable entry each: `harness tools`,",
        "# `harness x <name>`. Name the scenario when an operation cannot be undone.",
        "# [tools.deploy-staging]",
        '# run = "make deploy-staging"',
        '# about = "Deploy the current commit to staging"',
        "#",
        "# [tools.prod-migrate]",
        '# run = "make migrate-prod"',
        '# about = "Apply pending migrations to production"',
        '# scenario = "data-loss"',
        "",
        "# Project-specific irreversible actions (added to the built-in scenarios).",
        "# `command` is tried on each simple command of a line; `^` is its first word.",
        "# [[auth.rule]]",
        '# id = "prod-ssh"',
        '# scenario = "data-loss"',
        "# command = '^ssh\\s+(?:\\S+@)?prod-'",
        '# scope = "prod"',
        "",
    ]
    return "\n".join(lines)
