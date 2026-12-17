"""Wiring the engineer into agent tools.

An integration is a list of small, idempotent, reversible actions on files the
tool reads: hook entries merged into its settings (never touching entries that
belong to someone else), an instruction block between two markers, a link to the
harness skill. Each tool states honestly how far the wiring goes:

==============  ===========================================================
enforced        hooks installed and exercised end to end by this project
documented      hooks installed from the tool's published contract; not
                exercised end to end here
experimental    a plausible route that nobody here has verified
contract        the agent is told the contract (instructions, skill); nothing
                enforces it — pair it with `harness drive`
bridge          state is exchanged through the tool's own CLI or API
coexist         harness changes nothing; it stays out of the tool's way
channel         a way to reach the human
==============  ===========================================================
"""
from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
from pathlib import Path

from . import config, paths, util

SCOPES = ("user", "project", "local")
BLOCK_BEGIN = "<!-- harness:begin -->"
BLOCK_END = "<!-- harness:end -->"
_BLOCK = re.compile(re.escape(BLOCK_BEGIN) + r".*?" + re.escape(BLOCK_END), re.DOTALL)
_OURS = re.compile(r"harness[\"']?\s+hook\s+[a-z-]+\s+--agent\s+[a-z]+")
SKILL = "harness"

LEVELS = {
    "enforced": "hooks installed and exercised end to end",
    "documented": "hooks installed from the tool's published contract; not exercised end to end here",
    "experimental": "a plausible route, not verified",
    "contract": "instructions and skill only; nothing enforces them — pair with `harness drive`",
    "bridge": "state is exchanged through the tool's own CLI or API",
    "coexist": "nothing to install; harness stays out of its way",
    "channel": "a way to reach the human",
}


# --- shared pieces -----------------------------------------------------------------------

def launcher() -> str:
    """The command that starts this harness: this checkout's own launcher, by absolute path.

    Never the entry on PATH. Which entry that is depends on the shell that asks,
    and a hook command that changes with the shell makes a wired tool look out
    of date every time PATH does.
    """
    candidate = paths.source_root() / "bin" / "harness"
    if candidate.is_file():
        return str(candidate)
    return shutil.which("harness") or ""


def hook_command(event: str, agent: str, scope: str) -> str:
    tail = "hook %s --agent %s" % (event, agent)
    if scope == "project":
        # A shared file cannot name a path on someone's machine; and it must be
        # silent where harness is not installed.
        return "if command -v harness >/dev/null 2>&1; then harness %s; fi" % tail
    path = launcher()
    if path:
        return "%s %s" % (shlex.quote(path), tail)
    return "%s -m harness %s" % (shlex.quote(sys.executable), tail)


def contract_text() -> str:
    return (paths.DATA / "contract.md").read_text(encoding="utf-8").strip()


def contract_block() -> str:
    return "%s\n%s\n%s" % (BLOCK_BEGIN, contract_text(), BLOCK_END)


def skill_source() -> Path:
    return paths.DATA / "skill"


class Action:
    """One reversible change. ``state`` is ok | missing | outdated | foreign | n/a."""

    title = ""
    problem = ""  # why the file could not be read, when `state` raised

    def state(self) -> str:  # pragma: no cover - interface
        raise NotImplementedError

    def removable(self) -> bool:
        """Is something of ours there for ``remove`` to take out?"""
        return self.state() in ("ok", "outdated")

    def obstacle(self) -> str:
        """Why writing would fail part-way (a read-only file, say), known before anything is written; '' if none."""
        return ""

    def apply(self) -> str:  # pragma: no cover - interface
        raise NotImplementedError

    def remove(self) -> str:  # pragma: no cover - interface
        raise NotImplementedError


def _indent_of(text: str):
    """The indentation a JSON file already uses, so a rewrite changes only what it must."""
    match = re.search(r'^([ \t]+)"', text, re.MULTILINE)
    if not match:
        return 2
    return "\t" if "\t" in match.group(1) else len(match.group(1))


def _short(path: Path) -> str:
    text = str(path)
    home = str(Path.home())
    return "~" + text[len(home):] if text.startswith(home + os.sep) else text


def _read_exact(path: Path) -> str | None:
    """The file's text with its line endings as they are; None when there is no file.

    A file that is there but cannot be read is never taken for an empty one:
    writing "into" it would replace everything it holds.
    """
    try:
        with open(str(path), "r", encoding="utf-8", newline="") as handle:
            return handle.read()
    except FileNotFoundError:
        return None
    except UnicodeDecodeError:
        raise util.HarnessError("%s is not UTF-8 text; harness will not rewrite it" % _short(path)) from None
    except OSError as exc:
        raise util.HarnessError("cannot read %s (%s); harness will not overwrite it"
                                % (_short(path), exc.strerror or exc)) from None


def _obstacle(path: Path, check_file: bool = True) -> str:
    """Why harness could not write ``path``, found before anything is written; '' when it can.

    A file that was made read-only, or belongs to someone else, was left that way
    on purpose. A rewrite also needs the directory: the new text goes into a
    temporary file next to the old one.
    """
    if check_file and path.exists() and not os.access(str(path), os.W_OK):
        return "%s is read-only; harness leaves it as it is (make it writable, then run this again)" % _short(path)
    directory = path.parent
    while not directory.exists() and directory != directory.parent:
        directory = directory.parent
    if not os.access(str(directory), os.W_OK | os.X_OK):
        return "harness cannot write in %s (permission denied); it leaves %s as it is" % (_short(directory),
                                                                                        _short(path))
    return ""


def _require_writable(path: Path) -> None:
    problem = _obstacle(path)
    if problem:
        raise util.HarnessError(problem)


def _mode_of(path: Path, default: int = 0o644) -> int:
    try:
        return stat.S_IMODE(path.stat().st_mode)
    except OSError:
        return default


def _newline_of(text: str) -> str:
    return "\r\n" if "\r\n" in text else "\n"


def _without_last_newline(text: str) -> str:
    if text.endswith("\r\n"):
        return text[:-2]
    return text[:-1] if text.endswith("\n") else text


def _without_first_newline(text: str) -> str:
    if text.startswith("\r\n"):
        return text[2:]
    return text[1:] if text.startswith("\n") else text


def _remove_if_empty(*directories: Path) -> None:
    """Take back directories harness may have created; one that holds anything stays."""
    for directory in directories:
        try:
            directory.rmdir()
        except OSError:
            return


def _remove_empty_dirs(directory: Path, keep: Path) -> None:
    """The empty directories from ``directory`` up to ``keep``, which stays however empty.

    ``keep`` is where harness stops: a repository's root, or a tool's own home,
    which existed before harness and belongs to the tool.
    """
    chain = []
    current = directory
    while current != keep and keep in current.parents:
        chain.append(current)
        current = current.parent
    _remove_if_empty(*chain)


class HooksFile(Action):
    """Our hook commands inside a tool's JSON hooks file, next to everyone else's."""

    def __init__(self, path: Path, agent: str, scope: str, events, backup_dir: Path | None = None):
        self.path, self.agent, self.scope = Path(path), agent, scope
        self.events = events  # native event -> (harness event, matcher or None, timeout seconds)
        # Inside a repository the backup goes to harness's ignored directory, not next to a tracked file.
        self.backup_dir = backup_dir
        self.title = "hooks in %s" % _short(self.path)

    def _desired(self) -> dict:
        out = {}
        for native, (event, matcher, timeout) in self.events.items():
            group = {}
            if matcher:
                group["matcher"] = matcher
            group["hooks"] = [{"type": "command", "command": hook_command(event, self.agent, self.scope),
                               "timeout": timeout}]
            out[native] = group
        return out

    def _target(self) -> Path:
        return self.path.resolve() if self.path.is_symlink() else self.path

    def _load(self) -> dict:
        text = _read_exact(self._target())
        return {} if text is None else self._parse(text)

    def _parse(self, text: str) -> dict:
        try:
            data = json.loads(text if text.strip() else "{}")
        except json.JSONDecodeError as exc:
            raise util.HarnessError("%s is not valid JSON (%s); fix it, harness will not overwrite it"
                                    % (self.path, exc)) from None
        if not isinstance(data, dict):
            raise util.HarnessError("%s does not hold a JSON object; harness will not overwrite it" % self.path)
        return data

    @staticmethod
    def _is_ours(hook) -> bool:
        return isinstance(hook, dict) and bool(_OURS.search(str(hook.get("command", ""))))

    def _ours(self, data: dict) -> dict:
        found = {}
        hooks = data.get("hooks")
        if not isinstance(hooks, dict):
            return found
        for native, groups in hooks.items():
            for group in groups if isinstance(groups, list) else []:
                for hook in (group.get("hooks") or []) if isinstance(group, dict) else []:
                    if self._is_ours(hook):
                        found.setdefault(native, []).append((group.get("matcher"), hook.get("command"), hook.get("timeout")))
        return found

    def state(self) -> str:
        ours = self._ours(self._load())
        if not ours:
            return "missing"
        desired = {native: [(group.get("matcher"), group["hooks"][0]["command"], group["hooks"][0]["timeout"])]
                   for native, group in self._desired().items()}
        return "ok" if ours == desired else "outdated"

    def removable(self) -> bool:
        return self.state() != "missing" or self._backup_path().is_file()

    def obstacle(self) -> str:
        return _obstacle(self._target())

    def others(self) -> int:
        """How many hook commands in the file belong to someone else (they are left alone)."""
        count = 0
        hooks = self._load().get("hooks")
        for groups in (hooks or {}).values() if isinstance(hooks, dict) else []:
            for group in groups if isinstance(groups, list) else []:
                for hook in (group.get("hooks") or []) if isinstance(group, dict) else []:
                    if not self._is_ours(hook):
                        count += 1
        return count

    def _strip(self, data: dict) -> None:
        hooks = data.get("hooks")
        if not isinstance(hooks, dict):
            return
        for native in list(hooks):
            groups = hooks[native]
            if not isinstance(groups, list):
                continue
            kept = []
            for group in groups:
                if isinstance(group, dict) and isinstance(group.get("hooks"), list):
                    group["hooks"] = [hook for hook in group["hooks"] if not self._is_ours(hook)]
                    if not group["hooks"]:
                        continue
                kept.append(group)
            if kept:
                hooks[native] = kept
            else:
                del hooks[native]
        if not hooks:
            del data["hooks"]

    def _backup_path(self) -> Path:
        if self.backup_dir is None:
            return Path(str(self.path) + ".harness-backup")
        return self.backup_dir / (self.path.name + ".harness-backup")

    def _backup(self) -> None:
        """Keep the file as it was before harness first touched it (never a copy that already has our hooks)."""
        target = self._target()
        if not target.is_file():
            return
        try:
            if self._ours(self._load()):
                return
        except util.HarnessError:
            return
        backup = self._backup_path()
        backup.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(str(target), str(backup))

    def _drop_backup(self) -> None:
        """The backup is ours, and it is a copy of a file that may hold credentials: it does not outlive the wiring."""
        backup = self._backup_path()
        try:
            backup.unlink()
        except OSError:
            return
        if self.backup_dir is not None:
            # .harness/local too: the backup may be what made it, and harness makes it again when it needs it.
            _remove_if_empty(self.backup_dir, self.backup_dir.parent)

    def _write(self, data: dict) -> None:
        target = self._target()
        current = _read_exact(target)
        _require_writable(target)
        self._backup()
        text = json.dumps(data, indent=_indent_of(current or ""), ensure_ascii=False)
        if not current or current.endswith("\n"):
            text += "\n"
        if current and _newline_of(current) == "\r\n":
            text = text.replace("\n", "\r\n")
        util.atomic_write(target, text, mode=_mode_of(target))

    def _original(self, data: dict) -> str | None:
        """The backup's exact text, when taking our hooks out leaves what it held.

        Compared after the same pruning, so an empty list or object the file had
        before us does not count as a difference.
        """
        try:
            text = _read_exact(self._backup_path())
            held = self._parse(text) if text is not None else None
        except util.HarnessError:
            return None
        if held is None:
            return None
        self._strip(held)
        return text if held == data else None

    def apply(self) -> str:
        if self.state() == "ok":
            return ""
        data = self._load()
        self._strip(data)
        hooks = data.setdefault("hooks", {})
        for native, group in self._desired().items():
            hooks.setdefault(native, []).append(group)
        self._write(data)
        return "wrote %d hook(s) to %s" % (len(self.events), _short(self.path))

    def remove(self) -> str:
        if self.state() == "missing":
            if self._backup_path().is_file():
                self._drop_backup()
                return "removed the backup harness kept of %s" % _short(self.path)
            return ""
        target = self._target()
        _require_writable(target)
        data = self._load()
        self._strip(data)
        original = self._original(data)
        if original is not None:
            util.atomic_write(target, original, mode=_mode_of(target))  # byte for byte what it was
        elif data or self.path.is_symlink():
            self._write(data)
        else:
            # Nothing but our hooks was in it: an empty file would be the only trace left.
            self.path.unlink()
            if self.scope != "user":
                _remove_if_empty(self.path.parent)
            self._drop_backup()
            return "removed %s (it held only harness hooks)" % _short(self.path)
        self._drop_backup()
        return "removed harness hooks from %s" % _short(self.path)


class InstructionBlock(Action):
    """The contract, between two markers, in a Markdown file the tool always loads.

    Putting the block in and taking it out are exact inverses: the user's own
    text is never reflowed, and the file ends the way it ended before (with a
    final newline or without one), which is also how ``remove`` knows what to
    take back.
    """

    noun = "the contract"
    pattern = _BLOCK

    def __init__(self, path: Path, text: str | None = None, create: bool = True, keep: Path | None = None):
        self.path = Path(path)
        self.text = text
        self.create = create
        # A file harness created may have needed directories too (.qoder/rules); they go with it, up to here.
        self.keep = Path(keep) if keep is not None else self.path.parent
        self.title = "contract in %s" % _short(self.path)

    def _block(self) -> str:
        return self.text if self.text is not None else contract_block()

    def _target(self) -> Path:
        return self.path.resolve() if self.path.is_symlink() else self.path

    def _read(self) -> str | None:
        return _read_exact(self._target())

    def state(self) -> str:
        match = self.pattern.search(self._read() or "")
        if not match:
            return "missing"
        return "ok" if match.group(0).replace("\r\n", "\n") == self._block() else "outdated"

    def obstacle(self) -> str:
        return _obstacle(self._target())

    def apply(self) -> str:
        if self.state() == "ok":
            return ""
        target = self._target()
        current = self._read()
        if current is None:
            if not self.create:
                return ""
            util.atomic_write(target, self._block() + "\n")
            return "wrote %s to %s" % (self.noun, _short(self.path))
        _require_writable(target)
        newline = _newline_of(current)
        block = self._block().replace("\n", newline)
        match = self.pattern.search(current)
        if match:
            updated = current[:match.start()] + block + current[match.end():]
        elif not current:
            updated = block  # an empty file: it stays a file when the block comes out
        elif current.endswith("\n"):
            updated = current + newline + block + newline
        else:
            updated = current + newline + newline + block
        util.atomic_write(target, updated, mode=_mode_of(target))
        return "wrote %s to %s" % (self.noun, _short(self.path))

    def remove(self) -> str:
        current = self._read()
        match = self.pattern.search(current or "")
        if not match:
            return ""
        target = self._target()
        _require_writable(target)
        before, after = current[:match.start()], current[match.end():]
        if not before and after in ("\n", "\r\n"):
            target.unlink()  # harness created it: nothing but our block was ever in it
            _remove_empty_dirs(self.path.parent, self.keep)
            return "removed %s (it held only %s)" % (_short(self.path), self.noun)
        if after:
            # The file ended in a newline before us: one separator before the block, one newline after it.
            before, after = _without_last_newline(before), _without_first_newline(after)
        else:
            # It did not: the two newlines before the block are ours, and nothing follows it.
            before = _without_last_newline(_without_last_newline(before))
        util.atomic_write(target, before + after, mode=_mode_of(target))
        return "removed %s from %s" % (self.noun, _short(self.path))


class ImportLine(InstructionBlock):
    """``@AGENTS.md`` in CLAUDE.md, for a repository whose contract lives in AGENTS.md.

    The line sits between our markers, so harness can tell its own import from
    one the project wrote, and take only its own back.
    """

    LINE = "@AGENTS.md"
    noun = "the AGENTS.md import"

    def __init__(self, path: Path, agents_file: Path):
        super().__init__(path, text="%s\n%s\n%s" % (BLOCK_BEGIN, self.LINE, BLOCK_END))
        self.agents_file = Path(agents_file)
        self.title = "import of AGENTS.md in %s" % _short(self.path)

    def _already(self) -> bool:
        """The project's own file is AGENTS.md, or imports it by itself."""
        try:
            if self.path.exists() and self.agents_file.exists() and self.path.samefile(self.agents_file):
                return True
        except OSError:
            pass
        outside = _BLOCK.sub("", self._read() or "")
        return bool(re.search(r"(?m)^@(?:\./)?AGENTS\.md[ \t]*\r?$", outside))

    def state(self) -> str:
        current = self._read() or ""
        match = _BLOCK.search(current)
        if match and self.LINE not in match.group(0):
            return "ok"  # the contract itself is in this file: nothing to import
        if not match and self._already():
            return "ok"
        return super().state()

    def removable(self) -> bool:
        match = _BLOCK.search(self._read() or "")
        return bool(match) and self.LINE in match.group(0)

    def remove(self) -> str:
        if not self.removable():
            return ""  # an import the project wrote, or the contract: not ours to take out here
        return super().remove()


EXCLUDE_BEGIN = "# harness:begin"
EXCLUDE_END = "# harness:end"
_EXCLUDE_BLOCK = re.compile(re.escape(EXCLUDE_BEGIN) + r".*?" + re.escape(EXCLUDE_END), re.DOTALL)


def _holds_our_hooks(path: Path) -> bool:
    try:
        text = _read_exact(path)
    except util.HarnessError:
        return True  # cannot tell: it stays excluded
    return bool(text) and bool(_OURS.search(text))


class GitExclude(InstructionBlock):
    """A checkout-only file harness writes, listed in the repository's own exclude file.

    ``.claude/settings.local.json`` belongs to one checkout and is never committed.
    Left untracked, it fails the Definition-of-Done item `committed` for good. The
    exclude file (``git rev-parse --git-path info/exclude``) is not committed either,
    and it is shared by the repository's linked worktrees: the lines stay while any
    of them still has harness hooks in that file.
    """

    pattern = _EXCLUDE_BLOCK

    def __init__(self, root: Path, relative: str):
        self.root, self.relative = Path(root), relative
        self.text, self.create = None, True
        self.noun = "the exclusion of %s" % relative
        self.title = "git exclusion of %s" % relative
        self._found = None  # (exclude file, where the root sits in its working tree), once git was asked

    def _locate(self):
        if self._found is None:
            code, out, _ = util.git(self.root, "rev-parse", "--git-path", "info/exclude", "--show-prefix")
            lines = out.split("\n")  # an empty prefix was the last line, and went with the trailing whitespace
            self._found = (self.root / lines[0], lines[1] if len(lines) > 1 else "") if code == 0 and out else ()
        return self._found or None

    @property
    def path(self) -> Path:
        found = self._locate()
        return found[0] if found else self.root / self.relative

    @property
    def keep(self) -> Path:
        return self.path.parent.parent  # the git directory: an info/ directory harness had to make goes again

    def _target(self) -> Path:
        return self.path

    def _block(self) -> str:
        # Anchored to the top of the working tree; a glob character in a directory name is matched as itself.
        line = "/" + re.sub(r"([\\*?\[])", r"\\\1", self._locate()[1] + self.relative)
        return "%s\n%s\n%s" % (EXCLUDE_BEGIN, line, EXCLUDE_END)

    def _ignored_or_tracked(self) -> bool:
        if util.git(self.root, "check-ignore", "-q", "--", self.relative)[0] == 0:
            return True
        code, out, _ = util.git(self.root, "ls-files", "--", self.relative)
        return code == 0 and bool(out)

    def _holders(self, here: bool) -> list:
        """The checkouts of this repository whose copy of the file still holds harness hooks."""
        code, out, _ = util.git(self.root, "worktree", "list", "--porcelain")
        if code != 0 or self._locate() is None:
            return []
        prefix = self._locate()[1]
        this = util.git_toplevel(self.root)
        holders = []
        for line in out.splitlines():
            if not line.startswith("worktree "):
                continue
            tree = Path(line[len("worktree "):])
            if not here and this is not None and tree.resolve() == this.resolve():
                continue
            if _holds_our_hooks(tree / prefix / self.relative):
                holders.append(tree)
        return holders

    def state(self) -> str:
        if self._locate() is None:
            return "n/a"  # not a git repository: nothing counts the file as uncommitted
        match = self.pattern.search(self._read() or "")
        if match:
            return "ok" if match.group(0).replace("\r\n", "\n") == self._block() else "outdated"
        return "n/a" if self._ignored_or_tracked() else "missing"

    def removable(self) -> bool:
        return self.state() in ("ok", "outdated") and not self._holders(here=False)

    def apply(self) -> str:
        if self.state() in ("ok", "n/a"):
            return ""
        return super().apply()

    def remove(self) -> str:
        if self.state() not in ("ok", "outdated"):
            return ""
        holders = self._holders(here=True)
        if holders:
            return "kept %s in %s: %s still holds harness hooks" % (
                self.noun, _short(self.path), _short(holders[0] / self.relative))
        return super().remove()


class SkillLink(Action):
    """A link named ``harness`` in a tool's skills directory, pointing at this checkout's skill."""

    def __init__(self, directory: Path, keep: Path | None = None):
        self.directory = Path(directory)
        self.link = self.directory / SKILL
        # The skills directory goes when harness's link was all it held; the tool's home above it stays.
        self.keep = Path(keep) if keep is not None else self.directory.parent
        self.title = "skill in %s" % _short(self.link)

    def _made_by_harness(self) -> bool:
        """A link to a harness skill directory (…/harness/data/skill), in this checkout or an earlier one."""
        try:
            target = os.readlink(str(self.link))
        except OSError:
            return False
        return Path(target).parts[-3:] == ("harness", "data", "skill")

    def state(self) -> str:
        source = skill_source()
        if not source.is_dir():
            return "n/a"
        if self.link.is_symlink():
            try:
                if self.link.resolve() == source.resolve():
                    return "ok"
            except OSError:
                pass
            # Anyone can keep a skill called "harness" here; only a link of ours is ours to move.
            return "outdated" if self._made_by_harness() else "foreign"
        if self.link.exists():
            return "foreign"
        return "missing"

    def obstacle(self) -> str:
        return _obstacle(self.link, check_file=False)

    def apply(self) -> str:
        state = self.state()
        if state in ("ok", "n/a"):
            return ""
        if state == "foreign":
            return "left %s alone: it exists and harness did not put it there" % _short(self.link)
        self.directory.mkdir(parents=True, exist_ok=True)
        if self.link.is_symlink():
            self.link.unlink()
        try:
            os.symlink(str(skill_source()), str(self.link), target_is_directory=True)
        except OSError:
            shutil.copytree(str(skill_source()), str(self.link))
            return "copied the skill to %s (links are not available here)" % _short(self.link)
        return "linked the skill at %s" % _short(self.link)

    def remove(self) -> str:
        if self.link.is_symlink() and self.state() in ("ok", "outdated"):
            problem = _obstacle(self.link, check_file=False)
            if problem:
                raise util.HarnessError(problem)
            self.link.unlink()
            _remove_empty_dirs(self.directory, self.keep)
            return "removed %s" % _short(self.link)
        return ""


class NotifyCommand(Action):
    """``[notify] command`` in engineer.toml."""

    def __init__(self, command: str, label: str):
        self.command, self.label = command, label
        self.title = "notify channel (%s) in %s" % (label, _short(paths.engineer_config()))

    def state(self) -> str:
        current = str(config.load_engineer(refresh=True)["notify"].get("command") or "")
        if current == self.command:
            return "ok"
        return "foreign" if current else "missing"

    def apply(self) -> str:
        state = self.state()
        if state == "ok":
            return ""
        if state == "foreign":
            return "left [notify] command alone: another channel is configured"
        config.set_value(paths.engineer_config(), "notify", "command", self.command)
        config.load_engineer(refresh=True)
        return "set the notify channel to %s" % self.label

    def remove(self) -> str:
        if self.state() != "ok":
            return ""
        config.set_value(paths.engineer_config(), "notify", "command", "")
        config.load_engineer(refresh=True)
        return "cleared the notify channel"


# --- the tools -----------------------------------------------------------------------------

_CLAUDE_TOOLS = "Bash|Write|Edit|MultiEdit|NotebookEdit|mcp__.*"
CLAUDE_EVENTS = {
    "SessionStart": ("session-start", None, 20),
    "UserPromptSubmit": ("prompt", None, 15),
    "PreToolUse": ("pre-tool", _CLAUDE_TOOLS, 15),
    "PostToolUse": ("post-tool", _CLAUDE_TOOLS, 10),
    "Stop": ("stop", None, 120),
    "PreCompact": ("pre-compact", None, 15),
    "SessionEnd": ("session-end", None, 10),
}
CODEX_EVENTS = {
    "SessionStart": ("session-start", None, 20),
    "UserPromptSubmit": ("prompt", None, 15),
    "PreToolUse": ("pre-tool", None, 15),
    "PostToolUse": ("post-tool", None, 10),
    "Stop": ("stop", None, 120),
    "SessionEnd": ("session-end", None, 10),
}


class Tool:
    name = ""
    title = ""
    level = "contract"
    summary = ""
    scopes = ("user", "project")
    default_scope = "user"

    def home(self) -> Path | None:
        return None

    def present(self) -> str:
        """A short note when the tool is on this machine, else ''."""
        home = self.home()
        return _short(home) if home is not None and home.is_dir() else ""

    def actions(self, scope: str, project) -> list:
        """The changes that wire this tool in, its own piece first.

        The first action is the one that decides whether the tool counts as
        wired at a scope: later ones may be shared with other tools (the block
        in AGENTS.md is), and a shared piece alone says nothing about this tool.
        """
        return []

    def provided(self, scope: str) -> str:
        """Why nothing needs writing at this scope, when another route already brings harness in."""
        return ""

    def notes(self, scope: str) -> list:
        return []

    def facts(self) -> list:
        """Things worth showing in `harness doctor` that need no action."""
        return []


def _agents_md(project) -> Path:
    return project.root / "AGENTS.md"


class Claude(Tool):
    name, title, level = "claude", "Claude Code", "enforced"
    summary = "session brief, message log, authorization gate, stop gate, compaction and transcript hooks; skill; contract"
    scopes = ("user", "project", "local")

    def home(self) -> Path:
        return Path(os.environ.get("CLAUDE_CONFIG_DIR") or (Path.home() / ".claude")).expanduser()

    def present(self) -> str:
        found = shutil.which("claude")
        return found or super().present()

    def actions(self, scope: str, project) -> list:
        if scope == "user":
            return [HooksFile(self.home() / "settings.json", "claude", scope, CLAUDE_EVENTS),
                    InstructionBlock(self.home() / "CLAUDE.md"),
                    SkillLink(self.home() / "skills")]
        backups = project.local_dir / "backups"
        if scope == "local":
            return [HooksFile(project.root / ".claude" / "settings.local.json", "claude", scope, CLAUDE_EVENTS, backups),
                    GitExclude(project.root, ".claude/settings.local.json")]
        return [HooksFile(project.root / ".claude" / "settings.json", "claude", scope, CLAUDE_EVENTS, backups),
                InstructionBlock(_agents_md(project)),
                ImportLine(project.root / "CLAUDE.md", _agents_md(project))]

    def provided(self, scope: str) -> str:
        if scope != "user" or not claude_plugin_installed():
            return ""
        try:
            if HooksFile(self.home() / "settings.json", "claude", scope, CLAUDE_EVENTS).state() != "missing":
                return ""  # both are in: `harness doctor` says so, and `--remove` takes the settings hooks out
        except util.HarnessError:
            pass
        return ("Claude Code already has harness as a plugin, which brings the same hooks and the skill. "
                "Nothing was written: with both, every hook would run twice. To use settings hooks instead, "
                "uninstall the plugin first.")

    def notes(self, scope: str) -> list:
        notes = ["Alternative: install this repository as a Claude Code plugin instead "
                 "(`/plugin install harness --marketplace Danceiny/harness`). One or the other: with both, "
                 "every hook runs twice."]
        if scope == "project":
            notes.append("Project scope writes shared files; each engineer still needs `harness` on PATH "
                         "(the hooks are silent where it is missing).")
        return notes

    def facts(self) -> list:
        return _model_aliases(self.home() / "settings.json")


class Codex(Tool):
    name, title, level = "codex", "Codex CLI (ChatGPT)", "documented"
    summary = "the same hooks through Codex's hooks.json; skill; contract in AGENTS.md"

    def home(self) -> Path:
        return Path(os.environ.get("CODEX_HOME") or (Path.home() / ".codex")).expanduser()

    def present(self) -> str:
        return shutil.which("codex") or super().present()

    def actions(self, scope: str, project) -> list:
        if scope == "user":
            return [HooksFile(self.home() / "hooks.json", "codex", scope, CODEX_EVENTS),
                    InstructionBlock(self.home() / "AGENTS.md"),
                    SkillLink(self.home() / "skills")]
        return [HooksFile(project.root / ".codex" / "hooks.json", "codex", scope, CODEX_EVENTS,
                          project.local_dir / "backups"),
                InstructionBlock(_agents_md(project))]

    def notes(self, scope: str) -> list:
        return ["Codex reviews hooks before it runs them: open Codex, run `/hooks`, and trust the harness entries "
                "(again after every `harness integrate codex`, because the trust is tied to the file's content).",
                "Codex has no native \"ask\" for a tool call: an irreversible action is refused and a request is "
                "filed; you answer with `approve <id>` in the chat or `harness auth approve <id>`."]


class _SkillTool(Tool):
    """A tool harness reaches through the shared skill and AGENTS.md."""

    directory = ""

    def home(self) -> Path:
        return Path.home() / self.directory

    def actions(self, scope: str, project) -> list:
        if scope == "user":
            return [SkillLink(self.home() / "skills")]
        return [InstructionBlock(_agents_md(project))]

    def notes(self, scope: str) -> list:
        return ["Nothing enforces the contract in %s. For long tasks, let harness hold the loop: add a "
                "[runners.%s] command to engineer.toml and use `harness drive`." % (self.title, self.name)]


class ZCode(_SkillTool):
    name, title, level, directory = "zcode", "ZCode", "contract", ".zcode"
    summary = "skill and AGENTS.md contract; hooks through its Claude-format plugin loader are experimental"

    def notes(self, scope: str) -> list:
        return super().notes(scope) + [
            "Experimental: ZCode loads Claude-format plugins. Adding this repository as a plugin marketplace "
            "there should bring the hooks with it; nobody has verified that end to end."]


class Qoder(_SkillTool):
    name, title, level, directory = "qoder", "Qoder", "contract", ".qoder"
    summary = "skill, AGENTS.md contract and a project rule file"

    def actions(self, scope: str, project) -> list:
        actions = super().actions(scope, project)
        if scope == "project":
            actions.insert(0, InstructionBlock(project.root / ".qoder" / "rules" / "harness.md", keep=project.root))
        return actions


class MiniMax(_SkillTool):
    name, title, level, directory = "minimax", "MiniMax Code", "contract", ".minimax"
    summary = "skill and AGENTS.md contract"


class Dsh(Tool):
    name, title, level = "dsh", "dsh", "contract"
    summary = "AGENTS.md contract; `harness drive` once a runner is configured"
    scopes = ("project",)

    def home(self) -> Path:
        return Path.home() / ".dsh"

    def actions(self, scope: str, project) -> list:
        return [InstructionBlock(_agents_md(project))] if scope == "project" else []

    def notes(self, scope: str) -> list:
        return ["dsh exposes no hook or skill surface that harness knows. The contract rides in AGENTS.md; add a "
                "[runners.dsh] command to engineer.toml to let `harness drive` hold the loop."]


class Agents(Tool):
    name, title, level = "agents", "AGENTS.md and shared skills (any other agent tool)", "contract"
    summary = "the contract in AGENTS.md and the skill in ~/.agents/skills, for tools that read either"

    def home(self) -> Path:
        return Path.home() / ".agents"

    def present(self) -> str:
        return "always available"

    def actions(self, scope: str, project) -> list:
        if scope == "user":
            # ~/.agents is a convention, not a tool's home: harness usually makes it, and takes it back empty.
            return [SkillLink(self.home() / "skills", keep=Path.home())]
        return [InstructionBlock(_agents_md(project))]


class Orca(Tool):
    name, title, level = "orca", "Orca", "coexist"
    summary = "runs agents in panes with its own hooks; harness merges around them and records the pane per session"
    scopes = ()

    def present(self) -> str:
        for candidate in (Path("/Applications/Orca.app"), Path.home() / ".orca"):
            if candidate.exists():
                return _short(candidate)
        return ""

    def facts(self) -> list:
        facts = []
        for label, path in (("Claude Code", Claude().home() / "settings.json"), ("Codex", Codex().home() / "hooks.json")):
            count = _count_commands(path, ".orca/agent-hooks")
            if count:
                facts.append("%d Orca hook(s) in %s's file, left untouched" % (count, label))
        if os.environ.get("ORCA_PANE_KEY"):
            facts.append("this shell runs inside an Orca pane; sessions record it")
        return facts


class CCSwitch(Tool):
    name, title, level = "cc-switch", "CC Switch", "coexist"
    summary = "decides which provider and model sit behind an alias; harness routes by alias and never writes its files"
    scopes = ()

    def present(self) -> str:
        home = Path.home() / ".cc-switch"
        return _short(home) if home.is_dir() else ""

    def facts(self) -> list:
        return _model_aliases(Claude().home() / "settings.json")


class Key(Tool):
    name, title, level = "key", "Key (HappyClaw-family chat workspace)", "channel"
    summary = "approval requests, stalls and standing grants reach the human in their chat"
    scopes = ("user",)
    TOOL = "happyclaw-tool"

    def present(self) -> str:
        if os.environ.get("HAPPYCLAW_WORKSPACE_IPC") and shutil.which(self.TOOL):
            return "inside a Key workspace"
        return ""

    def actions(self, scope: str, project) -> list:
        if scope != "user" or not self.present():
            return []
        path = launcher() or "harness"
        return [NotifyCommand("%s channel key" % shlex.quote(path), "Key")]

    def notes(self, scope: str) -> list:
        if self.present():
            return ["Decisions typed in the chat (`approve <request id>`) reach harness through the agent tool's "
                    "prompt hook; a relay that calls `harness auth approve` itself must be listed under [auth] "
                    "channels and set HARNESS_HUMAN_CHANNEL to that name."]
        return ["Run `harness integrate key` inside a Key workspace (it sets HAPPYCLAW_WORKSPACE_IPC and provides "
                "`%s`). Elsewhere, point [notify] command at any program of yours." % self.TOOL]


class LoopX(Tool):
    name, title, level = "loopx", "LoopX", "bridge"
    summary = ("long-running goals: a task is pushed as a LoopX todo whose completion is validated by the task's "
               "Definition of Done (verified against loopx 2.3.0)")
    scopes = ()

    def present(self) -> str:
        from . import loopx
        return loopx.executable()

    def facts(self) -> list:
        from . import loopx
        found = loopx.version()
        return [found] if found else []

    def notes(self, scope: str) -> list:
        return ["Bind a goal per project with `harness loopx bind <goal-id>`; then `harness loopx push` (or every "
                "new task, while [loopx] mirror is on) adds the task to it. Claiming and completing the todo stay "
                "with LoopX's own lease protocol."]


class OpenViking(Tool):
    name, title, level = "openviking", "OpenViking", "bridge"
    summary = ("long-term memory: semantic recall in the brief and in `harness memory search`; remembered facts and "
               "closed-task case records are committed as sessions (built from the published HTTP API)")
    scopes = ()

    def present(self) -> str:
        from . import openviking
        try:
            return openviking.describe() or (shutil.which("ov") or "")
        except util.HarnessError as exc:
            return str(exc)

    def facts(self) -> list:
        from . import openviking
        if not openviking.enabled():
            return ["not configured: set [memory.openviking] url in engineer.toml, or configure the `ov` CLI"]
        return ["server reachable" if openviking.healthy() else "server not reachable right now (memory falls back to files)"]

    def notes(self, scope: str) -> list:
        return ["Nothing to install: with [memory] backend = \"auto\" harness uses the server the `ov` CLI is "
                "configured for. OpenViking's own agent plugins keep working next to harness's hooks."]


TOOLS = (Claude(), Codex(), ZCode(), Qoder(), MiniMax(), Dsh(), Agents(), LoopX(), OpenViking(),
         Orca(), CCSwitch(), Key())


def tool(name: str) -> Tool:
    wanted = (name or "").strip().lower()
    aliases = {"claude-code": "claude", "cc": "claude", "chatgpt": "codex", "openai": "codex",
               "minimax-code": "minimax", "mmx": "minimax", "ccswitch": "cc-switch", "keyclaw": "key",
               "happyclaw": "key", "agents-md": "agents", "agents.md": "agents", "viking": "openviking",
               "ov": "openviking"}
    wanted = aliases.get(wanted, wanted)
    for candidate in TOOLS:
        if candidate.name == wanted:
            return candidate
    raise util.HarnessError("unknown tool %r (known: %s)" % (name, ", ".join(item.name for item in TOOLS)))


def claude_plugin_installed() -> bool:
    """Is this repository an active Claude Code plugin (which brings the same hooks)?"""
    home = Claude().home()
    try:
        data = json.loads((home / "plugins" / "installed_plugins.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    plugins = data.get("plugins") if isinstance(data, dict) else None
    if not isinstance(plugins, dict):
        return False
    names = [str(name) for name in plugins if str(name).split("@", 1)[0] == SKILL]
    if not names:
        return False
    try:
        settings = json.loads((home / "settings.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        settings = {}
    enabled = settings.get("enabledPlugins") if isinstance(settings, dict) else None
    if not isinstance(enabled, dict):
        return True
    return any(enabled.get(name) is not False for name in names)  # installed and switched off is not wired


def _count_commands(path: Path, needle: str) -> int:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0
    count = 0
    hooks = data.get("hooks") if isinstance(data, dict) else None
    for groups in (hooks or {}).values() if isinstance(hooks, dict) else []:
        for group in groups if isinstance(groups, list) else []:
            for hook in (group.get("hooks") or []) if isinstance(group, dict) else []:
                if isinstance(hook, dict) and needle in str(hook.get("command", "")):
                    count += 1
    return count


_ALIAS_KEYS = (("opus", "ANTHROPIC_DEFAULT_OPUS_MODEL"), ("sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL"),
               ("haiku", "ANTHROPIC_DEFAULT_HAIKU_MODEL"), ("default", "ANTHROPIC_MODEL"))


def _model_aliases(settings: Path) -> list:
    """Which model each Claude alias resolves to here. Model names only: never keys or URLs."""
    try:
        data = json.loads(settings.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    env = data.get("env") if isinstance(data, dict) else None
    if not isinstance(env, dict):
        return []
    pairs = ["%s → %s" % (alias, env[key]) for alias, key in _ALIAS_KEYS
             if isinstance(env.get(key), str) and env[key].strip()]
    return ["model aliases in Claude Code's settings: " + ", ".join(pairs)] if pairs else []


# --- driving it ----------------------------------------------------------------------------

def plan(names, scope: str, project) -> list:
    """[(tool, scope, [actions])] for the tools asked for, or every tool present."""
    chosen = [tool(name) for name in names] if names else [item for item in TOOLS if item.present()]
    out = []
    for item in chosen:
        effective = scope or item.default_scope
        if effective not in item.scopes:
            out.append((item, effective, []))
            continue
        if effective in ("project", "local") and project is None:
            raise util.HarnessError("--scope %s needs a project: cd into the repository first" % effective)
        out.append((item, effective, item.actions(effective, project)))
    return out


def status_rows(project=None) -> list:
    """One row per tool for `harness doctor`: (tool, present, [(scope, action, state)]).

    A file harness cannot read gives that action the state ``unreadable``; the
    reason is in ``action.problem``.
    """
    rows = []
    for item in TOOLS:
        states = []
        for scope in item.scopes:
            if scope in ("project", "local") and project is None:
                continue
            for action in item.actions(scope, project):
                try:
                    states.append((scope, action, action.state()))
                except util.HarnessError as exc:
                    action.problem = str(exc)
                    states.append((scope, action, "unreadable"))
        rows.append((item, item.present(), states))
    return rows


def wiring(item, states) -> dict:
    """What `status_rows` found for one tool, as scope -> wired | stale | partial.

    A scope counts only when the tool's own piece (its first action) is there.
    """
    out = {}
    by_scope: dict = {}
    for scope, action, state in states:
        by_scope.setdefault(scope, []).append(state)
    for scope, found in by_scope.items():
        if found[0] not in ("ok", "outdated"):
            continue
        if "outdated" in found:
            out[scope] = "stale"
        elif any(state in ("missing", "unreadable") for state in found[1:]):
            out[scope] = "partial"
        else:
            out[scope] = "wired"
    return out


# --- channel adapters ------------------------------------------------------------------------

def channel_key(event: dict) -> int:
    """Deliver one notify event into the Key chat this runner belongs to."""
    lines = ["[%s] %s" % (event.get("engineer_name") or event.get("engineer") or "harness", event.get("title", ""))]
    if event.get("body"):
        lines.append(str(event["body"]))
    context = " · ".join(part for part in (event.get("project"), event.get("task"), event.get("request")) if part)
    if context:
        lines.append(context)
    argv = [Key.TOOL, "send_message", "--stdin"] + (["--urgent"] if event.get("urgent") else [])
    try:
        proc = subprocess.run(argv, input="\n".join(lines).encode("utf-8"), stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE, timeout=20)
    except (OSError, subprocess.TimeoutExpired) as exc:
        sys.stderr.write("harness channel key: %s\n" % exc)
        return 1
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr.decode("utf-8", "replace"))
    return proc.returncode


CHANNELS = {"key": channel_key}
