"""Authorization: what can be undone is done; what cannot needs the human's yes.

* Actions are *reversible by default*: nothing here slows ordinary work.
* An irreversible action belongs to a **scenario** (money, external-message,
  data-loss, exposure, publish, owner-decision). Tripwires catch the cases that
  can be seen in a command; the rest the agent declares with
  ``harness auth request``.
* A command line is read as the simple commands it will run (``shell.py``), so a
  tripwire fires on ``npm publish`` inside ``bash -c`` or after ``sudo``, and
  stays quiet for a commit message that merely mentions publishing.
* The human's answers are remembered for good. Three approvals in a row of the
  same thing turn into a **standing grant** — and "the same thing" is narrow on
  purpose: the same command run in the same place, or, for messages, the same
  recipient. A wider grant is the human's to give by hand.
* Only the human approves. The CLI refuses those commands without a terminal,
  and the tool hook refuses them inside an agent session.

The threat model is an over-eager agent, not an adversary with a shell: these
are tripwires and a memory, not a sandbox.
"""
from __future__ import annotations

import datetime as dt
import json
import os
import re
import sys
import time
from urllib.parse import urlsplit

from . import config, journal, lineage, notify, paths, shell, toml_compat, tripwires, util

ALLOW, ASK, DENY = "allow", "ask", "deny"
EXIT_ALLOW, EXIT_ASK, EXIT_DENY = 0, 3, 4
WILDCARD = "*"
NO_PROJECT = "-"  # asked outside any adopted repository: a place of its own, never "everywhere"

_REQUEST_KEEP_DAYS = 30  # decided requests stay this long; the journal keeps them for good


# --- policy ----------------------------------------------------------------------------

_OPTIONS = r"(?:\s+-\S+(?:\s+[^-\s]\S*)?)*"  # options, each with a value or without, before a subcommand


def _compile(pattern):
    # DOTALL: a quoted argument may span lines, and a rule must still see what follows it.
    return re.compile(str(pattern).replace("{options}", _OPTIONS), re.S) if pattern else None


def _listed(value) -> list:
    if not value:
        return []
    return [value] if isinstance(value, str) else list(value)


def _label(value: str) -> str:
    """A target as it appears in a scope: short, lower case, and never a secret (URLs become host/digest)."""
    value = value.strip().strip("'\"")
    if re.match(r"^https?://", value, re.I):
        return "%s/%s" % ((urlsplit(value).hostname or "url").lower(), util.digest(value, 8))
    cleaned = re.sub(r"[^\w.@:+/-]", "", value.lower())
    return cleaned if cleaned and len(cleaned) <= 48 and cleaned == value.lower() else util.digest(value, 10)


def _canonical(value) -> str:
    try:
        return json.dumps(value, sort_keys=True, ensure_ascii=True, default=str)
    except (TypeError, ValueError):
        return str(value)


class Match:
    """One tripwire tripped by one part of an action."""

    __slots__ = ("rule", "target", "basis", "exact", "text")

    def __init__(self, rule, target: str, basis: str, text: str):
        self.rule, self.target, self.basis, self.text = rule, target, basis, text
        # What a grant made by counting covers: exactly this action, unless the rule names a wider class —
        # "target" (the same recipient, when one is written) or "rule" (anything the rule catches).
        self.exact = not (rule.standing == "rule" or (rule.standing == "target" and target))

    @property
    def scope(self) -> str:
        if self.rule.standing == "rule":
            return self.rule.scope
        label = self.rule.scope + ((":" + self.target) if self.target else "")
        return ("%s#%s" % (label, util.digest(self.basis, 10))) if self.exact else label


class Rule:
    __slots__ = ("id", "scenario", "decision", "command", "unless", "targets", "detect", "tool", "target_input",
                 "path", "scope", "standing", "reason", "source")

    def __init__(self, raw: dict, source: str):
        self.id = str(raw.get("id") or "").strip()
        self.scenario = str(raw.get("scenario") or "").strip()
        self.decision = str(raw.get("decision") or ASK).strip().lower()
        self.command = _compile(raw.get("command"))
        self.unless = _compile(raw.get("unless"))
        self.targets = [_compile(item) for item in _listed(raw.get("target"))]
        self.detect = str(raw.get("detect") or "").strip()
        self.tool = _compile(raw.get("tool"))
        self.target_input = [str(item) for item in _listed(raw.get("target_input"))]
        self.path = [str(item) for item in _listed(raw.get("path"))]
        self.scope = re.sub(r"[#*\s]", "-", str(raw.get("scope") or self.id or self.scenario))
        self.standing = str(raw.get("standing") or "command").strip().lower()
        self.reason = str(raw.get("reason") or "")
        self.source = source

    def on_segment(self, segment, context):
        target, basis = "", ""
        if self.detect:
            try:
                hit = tripwires.DETECTORS[self.detect](segment, context)
            except Exception as exc:  # a detector that cannot read a command asks about it; it never waves it on
                journal.hook_error("detector " + self.detect, exc)
                hit = None if self.decision == ALLOW else tripwires.Hit("", "unread")
            if hit is None:
                return None
            target, basis = hit.target, hit.basis
        elif self.command is None or not self.command.search(segment.text):
            return None
        if self.unless is not None and self.unless.search(segment.text):
            return None
        fed = tripwires.fed_text(segment)  # `< message.txt`: what is in the file is part of what is done
        if not target and self.targets:
            seen = "\n".join((segment.full, segment.stdin[:65536], fed[:65536]))
            found = sorted({_label(match.group(match.lastindex or 0)) for pattern in self.targets
                            for match in pattern.finditer(seen)})
            target = "+".join(found) if len(found) <= 4 else "%d:%s" % (len(found), util.digest("+".join(found), 10))
        else:
            target = _label(target) if target else ""
        identity = "\0".join((context.where(segment), segment.full, segment.stdin, fed, basis))
        return Match(self, target, identity, segment.full)

    def on_tool(self, tool: str, tool_input):
        if self.tool is None or not tool or not self.tool.search(tool):
            return None
        if self.unless is not None and self.unless.search(tool):
            return None
        target = _label(tool)
        if isinstance(tool_input, dict) and self.target_input:
            to = [_canonical(tool_input[key]) for key in self.target_input
                  if tool_input.get(key) not in (None, "", [], {})]
            if to:
                return Match(self, "%s/%s" % (target, _label("+".join(to))), tool + "\0" + "+".join(to), tool)
        match = Match(self, target, tool + "\0" + _canonical(tool_input), tool)
        match.exact = True  # nothing names the recipient: a grant covers this very call
        return match

    def on_path(self, path: str):
        if not self.path or not path:
            return None
        real = os.path.realpath(os.path.expanduser(path))
        if not any(util.glob_match(candidate, pattern) for pattern in self.path for candidate in (path, real)):
            return None
        if self.unless is not None and self.unless.search(path):
            return None
        return Match(self, "", real, path)


class Policy:
    def __init__(self):
        self.scenarios: dict = {}
        self.rules: list = []
        self.auto_after = 3
        self.protected: tuple = tripwires.PROTECTED_BRANCHES
        self.problems: list = []

    def scenario(self, name: str) -> dict:
        return self.scenarios.get(name) or {}

    def mode(self, name: str) -> str:
        mode = str(self.scenario(name).get("mode") or ASK).lower()
        return mode if mode in (ALLOW, ASK, DENY) else ASK

    def threshold(self, name: str) -> int:
        value = self.scenario(name).get("auto_after", self.auto_after)
        try:
            return max(0, int(value))
        except (TypeError, ValueError):
            return self.auto_after


def _read_policy_file(path, policy: Policy) -> dict:
    try:
        return toml_compat.load(path)
    except FileNotFoundError:
        return {}
    except (toml_compat.TomlError, OSError) as exc:
        policy.problems.append("%s: %s" % (path, exc))
        return {}


def _add_rules(policy: Policy, raw_rules, source: str, front: list, tighten_only: bool = False) -> None:
    for raw in raw_rules or []:
        if not isinstance(raw, dict):
            continue
        try:
            rule = Rule(raw, source)
        except re.error as exc:
            policy.problems.append("%s rule %r: bad regular expression (%s)" % (source, raw.get("id"), exc))
            continue
        if not rule.id:
            policy.problems.append("%s: a rule has no id" % source)
            continue
        if rule.command is None and rule.tool is None and not rule.path and not rule.detect:
            policy.problems.append("%s rule %s: needs `command`, `tool` or `path`" % (source, rule.id))
            continue
        if rule.detect and rule.detect not in tripwires.DETECTORS:
            policy.problems.append("%s rule %s: no detector named %r (have: %s)" % (
                source, rule.id, rule.detect, ", ".join(sorted(tripwires.DETECTORS))))
            continue
        if rule.decision not in (ALLOW, ASK, DENY):
            policy.problems.append("%s rule %s: decision must be ask, allow or deny" % (source, rule.id))
            continue
        if rule.standing not in ("command", "target", "rule"):
            policy.problems.append("%s rule %s: standing must be \"command\", \"target\" or \"rule\""
                                   % (source, rule.id))
            continue
        if tighten_only and rule.decision == ALLOW:
            # A repository must not be able to grant itself authority.
            policy.problems.append("%s rule %s: a project rule cannot allow; ignored" % (source, rule.id))
            continue
        if rule.decision != ALLOW and rule.scenario not in policy.scenarios:
            policy.problems.append("%s rule %s: unknown scenario %r, treated as owner-decision"
                                   % (source, rule.id, rule.scenario))
            rule.scenario = "owner-decision"
        front.append(rule)


_policy_cache: dict = {}
_builtin_cache: dict = {}


def _builtin() -> dict:
    if not _builtin_cache:
        _builtin_cache.update(toml_compat.load(paths.DATA / "policy.default.toml"))
    return _builtin_cache


def load_policy(project=None, refresh: bool = False) -> Policy:
    """Built-in policy, overlaid by the engineer's, tightened by the project's."""
    key = (str(paths.home()), str(project.root) if project is not None else "")
    if not refresh and key in _policy_cache:
        return _policy_cache[key]
    policy = Policy()
    builtin = _builtin()
    user = _read_policy_file(paths.policy_file(), policy)
    try:
        settings = config.load_engineer()["auth"]
    except util.HarnessError as exc:
        policy.problems.append(str(exc))
        settings = config.ENGINEER_DEFAULTS["auth"]

    policy.scenarios = config.deep_merge(builtin.get("scenario") or {}, user.get("scenario") or {})
    try:
        policy.auto_after = int(settings.get("auto_after", 3))
    except (TypeError, ValueError):
        policy.auto_after = 3
    # The threshold: engineer.toml [auth] auto_after, overridden by policy.toml [defaults].
    override = (user.get("defaults") or {}).get("auto_after")
    if override is not None:
        try:
            policy.auto_after = max(0, int(override))
        except (TypeError, ValueError):
            policy.problems.append("policy.toml: [defaults] auto_after must be a number")
    protected = [str(name) for name in _listed(settings.get("protected_branches")) if str(name).strip()]

    disabled = set(str(item) for item in (user.get("disable") or []))
    for misplaced in [raw for raw in list(user.get("rule") or []) + list((user.get("scenario") or {}).values())
                      + [user.get("defaults") or {}] if isinstance(raw, dict) and "disable" in raw]:
        # The easy mistake: `disable = [...]` written under a [table], where TOML gives it to that table.
        policy.problems.append("policy.toml: `disable` is written inside %s and is ignored there; move the line "
                               "above the first [table]" % ("rule %s" % misplaced["id"] if misplaced.get("id")
                                                             else "a table"))
    user_rules, project_rules, builtin_rules = [], [], []
    _add_rules(policy, user.get("rule"), "policy.toml", user_rules)
    if project is not None and project.initialized:
        from . import contract  # late: the contract asks through this module when a change weakens it

        if project.problem:
            policy.problems.append(project.problem)
        try:
            # The project can add protected branches, never take one away.
            protected += [str(name) for name in _listed(project.config["auth"].get("protected_branches"))]
        except util.HarnessError as exc:
            policy.problems.append(str(exc))
        _add_rules(policy, list(contract.in_force(project)["rules"].values()), "project.toml", project_rules,
                   tighten_only=True)
    _add_rules(policy, [rule for rule in builtin.get("rule") or [] if rule.get("id") not in disabled],
               "built-in", builtin_rules)
    # Asked about in this order: the human's own rules, the built-ins, then the project's.
    policy.rules = user_rules + builtin_rules + project_rules
    policy.protected = tuple(dict.fromkeys(protected)) or tripwires.PROTECTED_BRANCHES
    _policy_cache[key] = policy
    return policy


def classify(policy: Policy, tool: str = "", segments=(), path: str = "", tool_input=None, context=None,
             exempted=None) -> list:
    """Every tripwire an action trips, in the order to ask about them.

    All of them, not the first: a broad rule that already has a standing grant
    must not hide a narrower one that has none. A rule with ``decision =
    "allow"`` (the human's exemption) takes the simple command it matches out of
    the reckoning, and nothing else; ``exempted`` collects the ids of those that did.
    """
    context = context or tripwires.Context()
    exempt = [rule for rule in policy.rules if rule.decision == ALLOW]
    live = [rule for rule in policy.rules if rule.decision != ALLOW]
    found: list = []

    def waved(test) -> bool:
        for rule in exempt:
            if test(rule):
                if exempted is not None and rule.id not in exempted:
                    exempted.append(rule.id)
                return True
        return False

    for segment in segments:
        if waved(lambda rule: rule.on_segment(segment, context)):
            continue
        found += [match for match in (rule.on_segment(segment, context) for rule in live) if match]
    if tool and not waved(lambda rule: rule.on_tool(tool, tool_input)):
        found += [match for match in (rule.on_tool(tool, tool_input) for rule in live) if match]
    if path and not waved(lambda rule: rule.on_path(path)):
        found += [match for match in (rule.on_path(path) for rule in live) if match]
    return found


# --- self-protection (not configurable) --------------------------------------------------

_AUTHORITY_FILES = ("auth.json", "policy.toml", "engineer.toml")
_AUTHORITY_DIRS = ("journal", "evidence", "contracts")
_HUMAN_VERBS = {("auth", "approve"), ("auth", "deny"), ("auth", "grant"), ("auth", "revoke")}
_WRITES = {">", ">>", ">|", "&>", "&>>", "<>"}
_READERS = {
    "cat", "head", "tail", "less", "more", "grep", "egrep", "fgrep", "rg", "ag", "wc", "ls", "stat", "file",
    "diff", "cmp", "md5", "md5sum", "shasum", "sha256sum", "bat", "jq", "yq", "awk", "gawk", "sort", "uniq", "cut",
    "nl", "od", "xxd", "hexdump", "strings", "test", "[", "[[", "echo", "printf", "readlink", "realpath",
    "basename", "dirname", "du", "tree", "column", "tr", "cd", "pushd", "harness", "sed", "find", "open", "view",
}
_COPIERS = {"cp", "rsync", "install", "ln", "scp"}
_DESTROYERS = {"rm", "mv", "rmdir", "unlink", "shred", "truncate"}
_INTERPRETERS = re.compile(r"^(?:python[\d.]*|perl|ruby|node|deno|bun|php|osascript|lua)$")
# Programs that run, type or schedule what they are handed — where a terminal an agent made, or the human's own,
# would run the command for it.
_CARRIERS = {
    "script", "expect", "autoexpect", "unbuffer", "empty", "reptyr", "dtach", "abduco", "socat", "tmux", "screen",
    "zellij", "at", "batch", "crontab", "launchctl", "systemd-run", "osascript", "xdotool", "ydotool", "cliclick",
    "wezterm", "kitty", "kitten", "xterm", "gnome-terminal", "konsole", "alacritty", "ghostty", "open",
}
_GAP = r"[\"'\],\s\\]{1,8}"  # between words as typed, or as items of a list in some language
_HUMAN_PHRASE = re.compile(
    r"harness(?:\.py)?" + _GAP + r"(?:-C" + _GAP + r"[^\s\"',]+" + _GAP + r")?(?:auth" + _GAP +
    r"(?:approve|deny|grant|revoke)\b|auth" + _GAP + r"policy\b[^\n;|&]*--edit|setup\b[^\n;|&]*--force"
    r"|integrate\b[^\n;|&]*--remove|init\b[^\n;|&]*--accept)")
_NAMES_AUTHORITY = re.compile(r"(?:\.harness|HARNESS_HOME\}?)/(?:auth\.json|policy\.toml|engineer\.toml)\b")
_READ_TOOL = re.compile(r"(?i)^(?:read|view|glob|grep|ls|list|search|find|notebookread)|read_file|_read$")
_HOOK_LINE = re.compile(r"harness(?:\.py)?[\"'\\]*\s+hook\s")
_ONLY_HUMAN = ("Only the human decides an authorization: they type `approve <request id>` in the chat, "
               "or run `harness auth approve <request id>` in their own terminal.")


def protected_paths() -> list:
    home = paths.home()
    return [str(home / name) for name in _AUTHORITY_FILES]


def _authority() -> tuple:
    """(files, directories, home, spellings of home) that hold this engineer's authority and its record."""
    written = os.path.normpath(os.path.abspath(str(paths.home())))
    home = os.path.realpath(written)
    return ({os.path.join(home, name) for name in _AUTHORITY_FILES},
            tuple(os.path.join(home, name) for name in _AUTHORITY_DIRS), home, {written, home})


def _in_home(word: str, segment, spellings) -> str:
    """The real path ``word`` names when that is the engineer home or inside it, else ''.

    Cheap on purpose: only a word that spells a path under the home is resolved,
    so a command with thousands of arguments costs no file-system calls.
    """
    value = shell.expand(word, segment.variables)
    if not value or "$" in value or "`" in value:
        return ""
    if not os.path.isabs(value):
        if not segment.cwd:
            return ""
        value = os.path.join(segment.cwd, value)
    value = os.path.normpath(value)
    if not any(value == spelling or value.startswith(spelling + os.sep) for spelling in spellings):
        return ""
    try:
        return os.path.realpath(value)
    except (OSError, ValueError):
        return ""


def _guarded(path: str, files, directories) -> str:
    if not path:
        return ""
    if path in files:
        return path
    for directory in directories:
        if path == directory or path.startswith(directory + os.sep):
            return directory
    return ""


def _harness_words(segment):
    """The arguments of a ``harness`` invocation, or None when the command is something else."""
    name, args = segment.name, segment.args
    if name not in ("harness", "harness.py"):
        if not (re.match(r"^python[\d.]*$", name) and args and os.path.basename(args[0]) in ("harness", "harness.py")):
            return None
        args = args[1:]
    words, index = [], 0
    while index < len(args):
        if args[index] == "-C":
            index += 2
            continue
        words.append(args[index])
        index += 1
    return words


def _human_only(segment) -> str:
    words = _harness_words(segment)
    if words is None:
        if (segment.name in _CARRIERS or _INTERPRETERS.match(segment.name)) and _HUMAN_PHRASE.search(
                " ".join(segment.args) + "\n" + segment.stdin):
            return _ONLY_HUMAN + " Handing the command to `%s` does not make it theirs." % segment.name
        if "--uninstall" in segment.args:
            installer = os.path.realpath(str(paths.source_root() / "install.sh"))
            scripts = [segment.program] + [word for word in segment.args[:2] if not word.startswith("-")]
            if any(shell.resolve(script, segment) == installer for script in scripts
                   if os.path.basename(script) == "install.sh"):
                return "Taking harness off this machine is the human's to do."
        return ""
    verbs = [word for word in words if not word.startswith("-")]
    if tuple(verbs[:2]) in _HUMAN_VERBS or (verbs[:2] == ["auth", "policy"] and "--edit" in words):
        return _ONLY_HUMAN
    if verbs[:1] == ["setup"] and "--force" in words:
        return "Rewriting this engineer's settings is the human's to do (`harness setup --force` in their terminal)."
    if verbs[:1] == ["integrate"] and "--remove" in words:
        return "Unwiring harness from the agent tools is the human's to do."
    if verbs[:1] == ["init"] and "--accept" in words:
        return "Accepting a change to the project contract is the human's decision."
    return ""


def _touches_authority(segment, files, directories, home: str, spellings) -> str:
    """The protected file or directory this simple command would change, or ''."""
    for operator, target in segment.redirects:
        if operator in _WRITES:
            hit = _guarded(_in_home(target, segment, spellings), files, directories)
            if hit:
                return hit
    if not segment.words:
        return ""
    name, args = segment.name, segment.args
    touched, whole = [], -1
    for index, word in enumerate(args):
        for piece in {word, word.split("=", 1)[-1]}:
            path = _in_home(piece, segment, spellings)
            hit = _guarded(path, files, directories)
            if hit:
                touched.append((index, hit))
            if path and path == home:
                whole = index
    if whole >= 0 and (name in _DESTROYERS or (name == "find" and "-delete" in args)):
        return home
    if whole == len(args) - 1 and name in _COPIERS and any(
            os.path.basename(word.rstrip("/")) in _AUTHORITY_FILES + _AUTHORITY_DIRS for word in args[:-1]):
        return home  # copied into the home under a protected name
    if not touched:
        if _INTERPRETERS.match(name):  # code we cannot read: refuse it when it names the files
            text = " ".join(args) + "\n" + segment.stdin
            if _NAMES_AUTHORITY.search(text) or any(path in text for path in list(files) + protected_paths()):
                return "a file under %s" % home
        return ""
    if name in _READERS:
        rewrites = (name == "sed" and any(word.startswith(("-i", "--in-place")) for word in args)) or (
            name == "find" and any(word in ("-delete", "-exec", "-execdir") for word in args))
        if not rewrites:
            return ""
    if name in _COPIERS and all(index != len(args) - 1 for index, _hit in touched):
        return ""  # copied from, not onto
    return touched[0][1]


def _would_unwire(path: str, tool_input) -> bool:
    """Would this edit take harness's hooks out of a file that carries them?"""
    if not isinstance(tool_input, dict):
        return False
    try:
        if os.path.getsize(path) > 512 * 1024:
            return False
        with open(path, "r", encoding="utf-8", errors="replace") as handle:
            before = handle.read()
    except OSError:
        return False
    if not _HOOK_LINE.search(before):
        return False
    after = before
    if isinstance(tool_input.get("content"), str):
        after = tool_input["content"]
    else:
        edits = tool_input.get("edits") if isinstance(tool_input.get("edits"), list) else [tool_input]
        for edit in edits:
            old, new = (edit or {}).get("old_string"), (edit or {}).get("new_string")
            if isinstance(old, str) and isinstance(new, str) and old:
                after = after.replace(old, new) if edit.get("replace_all") else after.replace(old, new, 1)
    return not _HOOK_LINE.search(after)


def tamper_reason(tool: str = "", segments=(), path: str = "", tool_input=None) -> str:
    """Why an agent must not do this, or '' when it is not about the authority itself.

    Holds everywhere, adopted repository or not: the authority is the engineer's,
    not a project's.
    """
    files, directories, home, spellings = _authority()
    for segment in segments:
        reason = _human_only(segment)
        if reason:
            return reason
        hit = _touches_authority(segment, files, directories, home, spellings)
        if hit:
            return "%s holds this engineer's authority and its record; only the human changes it." % hit
    if path and not _READ_TOOL.search(tool or ""):
        real = os.path.realpath(os.path.abspath(os.path.expanduser(path)))
        hit = _guarded(real, files, directories)
        if hit:
            return "%s holds this engineer's authority and its record; only the human changes it." % hit
        if _would_unwire(real, tool_input):
            return ("That edit would take harness's hooks out of %s. Unwiring harness is the human's to do "
                    "(`harness integrate --remove` in their terminal)." % path)
    return ""


# --- state -------------------------------------------------------------------------------

def _empty_state() -> dict:
    return {"requests": {}, "streaks": {}, "grants": [], "agents": []}


def _state():
    return util.updating_json(paths.auth_state(), _empty_state, mode=0o600)


_REQUEST_FIELDS = ("id", "scenario", "scope", "project", "state")


def _check(state) -> None:
    """Refuse a ledger whose shape is wrong: guessing at what it meant could wave something through."""
    sound = isinstance(state, dict)
    if sound:
        for key, default in _empty_state().items():
            state.setdefault(key, default)
        sound = (isinstance(state["requests"], dict) and isinstance(state["streaks"], dict)
                 and isinstance(state["grants"], list) and isinstance(state["agents"], list)
                 and all(isinstance(request, dict) and all(isinstance(request.get(name), str)
                                                           for name in _REQUEST_FIELDS)
                         for request in state["requests"].values())
                 and all(isinstance(grant, dict) and isinstance(grant.get("id"), str)
                         and isinstance(grant.get("scenario"), str) for grant in state["grants"]))
    if not sound:
        raise util.HarnessError("%s does not hold a ledger of approvals (restore it, or move it away to start "
                                "an empty one — standing grants are lost with it)" % paths.auth_state())


def _read_state() -> dict:
    state = util.read_json(paths.auth_state())
    state = _empty_state() if state is None else state
    _check(state)
    return state


def problem() -> str:
    """Why the record of approvals cannot be read, or ''."""
    try:
        _read_state()
    except (util.HarnessError, OSError, ValueError) as exc:
        return str(exc)
    return ""


def _settings() -> dict:
    try:
        return config.load_engineer()["auth"]
    except util.HarnessError:
        return config.ENGINEER_DEFAULTS["auth"]


def _normalise(state: dict) -> None:
    _check(state)
    moment = util.now()
    cfg = _settings()
    request_ttl = dt.timedelta(hours=float(cfg.get("request_ttl_hours") or 24))
    approval_ttl = dt.timedelta(hours=float(cfg.get("approval_ttl_hours") or 4))
    keep = dt.timedelta(days=_REQUEST_KEEP_DAYS)
    for ident in list(state["requests"]):
        request = state["requests"][ident]
        created = _when(request.get("created")) or moment
        if request["state"] == "pending" and moment - created > request_ttl:
            request["state"] = "expired"
            request["decided"] = util.iso(moment)
        elif request["state"] == "approved":
            decided = _when(request.get("decided")) or created
            if moment - decided > approval_ttl:
                request["state"] = "expired"
        if request["state"] != "pending" and moment - created > keep:
            del state["requests"][ident]
    state["grants"] = [grant for grant in state["grants"]
                       if not grant.get("expires") or (_when(grant["expires"]) or moment) > moment]


def _when(text):
    if not text:
        return None
    try:
        return util.parse_iso(text)
    except util.HarnessError:
        return None


def _key(scenario: str, project_key: str, scope: str) -> str:
    return "%s|%s|%s" % (scenario, project_key, scope)


def fingerprint(command: str) -> str:
    return util.digest(" ".join((command or "").split()), 16) if command else ""


def project_key(project) -> str:
    """The project as this engineer's memory knows it: its name, tied to where the repository lives.

    A grant follows the repository it was given in (and its worktrees). Another
    repository that calls itself by the same name is another project.
    """
    if project is None:
        return NO_PROJECT
    try:
        ident = project.id
    except util.HarnessError:
        ident = paths.derive_project_id(project.root)
    return "%s@%s" % (ident, paths.place(project.root))


def project_name(key: str) -> str:
    return "no project" if key == NO_PROJECT else key.split("@", 1)[0]


def _kind(origin: str) -> str:
    """Which kind of question a request is: a tripwire's (the native prompt included), the agent's own, the contract's."""
    return origin if origin in ("declared", "contract") else "tripwire"


def _covers(grant: dict, scenario: str, scope: str, key: str, kind: str) -> bool:
    if grant["scenario"] != scenario or kind == "contract":
        return False
    project = grant.get("project", WILDCARD)
    if project not in (WILDCARD, key) and not key.startswith(project + "@"):
        return False
    wanted = grant.get("scope", WILDCARD)
    if grant.get("source") == "manual":  # the human's own words: a label covers everything filed under it
        return wanted == WILDCARD or wanted == scope or scope.startswith((wanted + ":", wanted + "#"))
    return wanted == scope and grant.get("origin", "tripwire") == kind


def _find_grant(state: dict, scenario: str, scope: str, key: str, kind: str = "tripwire"):
    for grant in state["grants"]:
        if _covers(grant, scenario, scope, key, kind):
            return grant
    return None


# --- the gate ----------------------------------------------------------------------------

class Decision:
    def __init__(self, action: str, reason: str = "", scenario: str = "", scope: str = "",
                 rule: str = "", request: dict | None = None, grant: dict | None = None, grants=(),
                 mark: str = "", what: str = ""):
        self.action, self.reason = action, reason
        self.scenario, self.scope, self.rule = scenario, scope, rule
        self.request, self.grant, self.grants = request, grant, list(grants)
        self.mark, self.what = mark, what

    def as_dict(self) -> dict:
        return {"action": self.action, "reason": self.reason, "scenario": self.scenario,
                "scope": self.scope, "rule": self.rule,
                "request": (self.request or {}).get("id", ""), "grant": (self.grant or {}).get("id", "")}


def tool_fields(tool: str, tool_input) -> tuple:
    """(command, path) from a tool call's input, across agent tools' shapes."""
    command, path = "", ""
    if isinstance(tool_input, dict):
        for key in ("command", "cmd", "script"):
            value = tool_input.get(key)
            if isinstance(value, list):
                value = " ".join(str(part) for part in value)
            if isinstance(value, str) and value.strip():
                command = value
                break
        for key in ("file_path", "path", "notebook_path", "filename"):
            value = tool_input.get(key)
            if isinstance(value, str) and value.strip():
                path = value
                break
    elif isinstance(tool_input, str):
        command = tool_input
    return command, path


def effect_of(policy: Policy, rule) -> str:
    """What a match on this tripwire leads to, before grants: the rule and its scenario's mode together."""
    if rule.decision == ALLOW:
        return ALLOW
    mode = policy.mode(rule.scenario)
    if rule.decision == DENY or mode == DENY:
        return DENY
    return ALLOW if mode == ALLOW else ASK


def read(command: str, cwd: str = "") -> list:
    """A command line as the simple commands it will run."""
    return shell.parse(command, cwd, {"HARNESS_HOME": str(paths.home())}) if command else []


def _mark(tool: str, command: str, path: str, tool_input) -> str:
    """What a one-time approval is bound to: exactly this action."""
    if command:
        return fingerprint(command)
    return util.digest((path or "") + "\0" + (tool or "") + "\0" + _canonical(tool_input), 16)


def _describe(matches, tool: str, command: str, path: str, tool_input) -> str:
    """What the human is asked about: the part that tripped the wire first, then the line it sits in."""
    if command:
        whole = util.one_line(command, 300)
        parts = list(dict.fromkeys(util.one_line(match.text, 200) for match in matches if match.text))
        shown = "; ".join(parts[:3])
        if not shown or shown == " ".join(command.split()):
            return whole
        return util.one_line("%s   [in: %s]" % (shown, util.one_line(command, 160)), 400)
    if path:
        return util.one_line(path, 300)
    return util.one_line("%s %s" % (tool, _canonical(tool_input) if tool_input else ""), 300)


def inspect(project, tool: str = "", command: str = "", path: str = "", tool_input=None, cwd: str = "",
            segments=None) -> Decision:
    """Classify without side effects: what would happen, and why."""
    cwd = cwd or os.getcwd()
    segments = read(command, cwd) if segments is None else segments
    reason = tamper_reason(tool, segments, path, tool_input)
    if reason:
        return Decision(DENY, reason, rule="self-approval")
    policy = load_policy(project)
    context = tripwires.Context(cwd, str(project.root) if project is not None else "", policy.protected)
    exempted: list = []
    matches = classify(policy, tool, segments, path, tool_input, context, exempted)
    if not matches:
        if exempted:  # say which of the human's exemptions let it through
            return Decision(ALLOW, "exempted by rule %s in this engineer's policy" % ", ".join(exempted),
                            rule=exempted[0])
        return Decision(ALLOW)
    key = project_key(project)
    state, covered, uncovered = None, [], []
    for match in matches:
        rule = match.rule
        title = policy.scenario(rule.scenario).get("title") or rule.scenario
        why = "%s — %s" % (title, rule.reason or rule.id)
        effect = effect_of(policy, rule)
        if effect == DENY:
            return Decision(DENY, "%s. This engineer's policy forbids it." % why.rstrip(". "), rule.scenario,
                            match.scope, rule.id)
        if effect == ALLOW:
            continue
        if state is None:
            try:
                state = _read_state()
                _normalise(state)
            except Exception as exc:
                return Decision(DENY, "%s. The record of approvals cannot be read (%s), so nothing that needs one "
                                      "can run until the human repairs it." % (why.rstrip(". "), exc),
                                rule.scenario, match.scope, "unreadable-ledger")
        grant = _find_grant(state, rule.scenario, match.scope, key)
        if grant is not None:
            covered.append(grant)
        else:
            uncovered.append((match, why))
    if not uncovered:
        return Decision(ALLOW, ("standing grant %s" % covered[0]["id"]) if covered else "",
                        grant=covered[0] if covered else None, grants=covered)
    # One question per action: filed under the first wire without a grant, and naming every other one,
    # so a yes is a yes to the whole line as it is shown.
    first, why = uncovered[0]
    others = list(dict.fromkeys(reason for _match, reason in uncovered[1:] if reason != why))
    if others:
        why = "%s; and also: %s" % (why.rstrip(". "), "; ".join(reason.rstrip(". ") for reason in others[:3]))
    asked = Decision(ASK, why, first.rule.scenario, first.scope, first.rule.id)
    asked.mark = _mark(tool, command, path, tool_input)
    asked.what = _describe([match for match, _why in uncovered], tool, command, path, tool_input)
    return asked


def failsafe(tool: str, command: str, path: str, tool_input, cwd: str, error) -> Decision:
    """The gate itself broke. Decide from the built-in tripwires alone, and let nothing that trips one through.

    Hooks fail open so that a defect in harness cannot stop ordinary work; this
    is the exception that keeps a broken state file from switching the wires off.
    """
    segments = read(command, cwd or os.getcwd())
    reason = tamper_reason(tool, segments, path, tool_input)
    if reason:
        return Decision(DENY, reason, rule="self-approval")
    policy = Policy()
    policy.scenarios = dict(_builtin().get("scenario") or {})
    _add_rules(policy, _builtin().get("rule"), "built-in", policy.rules)
    for match in classify(policy, tool, segments, path, tool_input, tripwires.Context(cwd)):
        return Decision(
            DENY, "%s — and harness could not weigh it (%s: %s). Nothing that trips a wire runs while harness is "
                  "broken; `harness doctor` shows what to repair." % (match.rule.reason or match.rule.id,
                                                                    type(error).__name__, error),
            match.rule.scenario, match.scope, match.rule.id)
    return Decision(ALLOW)


def gate(project, tool: str = "", command: str = "", path: str = "", session: str = "", task: str = "",
         tool_use_id: str = "", native: bool = False, tool_input=None, cwd: str = "", segments=None,
         preview=None) -> Decision:
    """Decide a tool call, with memory: uses grants and approvals, files a request when it must ask."""
    decision = preview or inspect(project, tool, command, path, tool_input, cwd, segments)
    if decision.action == DENY:
        journal.log("auth.deny", project=project, rule=decision.rule, scenario=decision.scenario,
                    what=util.one_line(command or path or tool, 200))
        return decision
    if decision.action == ALLOW:
        for grant in decision.grants:
            _use_grant(grant["id"])
            journal.log("auth.auto", project=project, grant=grant["id"], scenario=grant["scenario"],
                        scope=grant.get("scope", WILDCARD), what=util.one_line(command or path or tool, 200))
        return decision
    request, status = file_request(
        project, decision.scenario, decision.scope, decision.what, command=command, rule=decision.rule,
        origin="native" if native else "tripwire", task=task, session=session, tool_use_id=tool_use_id,
        reason=decision.reason, mark=decision.mark)
    decision.request = request
    if status == "approved":
        decision.action = ALLOW
        decision.reason = "approved by the human (%s)" % request["id"]
    elif status == "granted":
        decision.action = ALLOW
    return decision


def _use_grant(grant_id: str) -> None:
    with _state() as state:
        for grant in state["grants"]:
            if grant["id"] == grant_id:
                _count_use(state, grant)


def _count_use(state: dict, grant: dict) -> None:
    """A standing grant let an action through: count it, and spend the approvals it replaces.

    The approval that completed the streak is still waiting to be used; left alone
    it would outlive the grant and let one more action through after a revoke.
    """
    grant["uses"] = int(grant.get("uses") or 0) + 1
    grant["last_used"] = util.iso(util.now())
    _spend_covered(state, grant, "used")


def _spend_covered(state: dict, grant: dict, to_state: str) -> None:
    for request in state["requests"].values():
        if request["state"] != "approved":
            continue
        if not _covers(grant, request["scenario"], request["scope"], request["project"],
                       _kind(request.get("origin", ""))):
            continue
        request["state"] = to_state
        request["used"] = util.iso(util.now())


def file_request(project, scenario: str, scope: str, what: str, command: str = "", rule: str = "",
                 origin: str = "declared", task: str = "", session: str = "", tool_use_id: str = "",
                 reason: str = "", mark: str = "") -> tuple:
    """Ask the human. Returns (request, status): ``granted`` | ``approved`` | ``pending``.

    ``granted`` means a standing grant covers it (no request is filed);
    ``approved`` means the human already said yes to exactly this and the yes is
    now spent. A yes answers one question: the same scenario and scope, asked the
    same way, about the same command or description.
    """
    policy = load_policy(project)
    if scenario not in policy.scenarios:
        raise util.HarnessError("unknown scenario %r (known: %s)" % (scenario, ", ".join(sorted(policy.scenarios))))
    scope = (scope or scenario).strip()
    key, kind = project_key(project), _kind(origin)
    mark = mark or fingerprint(command) or fingerprint("what: " + what)
    if kind == "declared" and "#" not in scope:
        # The asker chose the label; what was asked is part of the scope, so approvals of different things
        # under one label never add up to a standing grant for the label.
        scope = "%s#%s" % (scope, mark[:10])
    fresh, spent, grant = None, None, None
    with _state() as state:
        _normalise(state)
        grant = _find_grant(state, scenario, scope, key, kind)
        if grant is not None:
            _count_use(state, grant)
        else:
            for request in state["requests"].values():
                if (request["scenario"], request["scope"], request["project"]) != (scenario, scope, key):
                    continue
                if request.get("fingerprint", "") != mark or _kind(request.get("origin", "")) != kind:
                    continue
                if request["state"] == "approved":
                    request["state"] = "used"
                    request["used"] = util.iso(util.now())
                    spent = dict(request)
                    break
                if request["state"] == "pending":
                    if tool_use_id:
                        request["tool_use_id"] = tool_use_id
                    if origin == "native":
                        request["origin"] = "native"
                    fresh = dict(request)
                    fresh["_existing"] = True
                    break
            if spent is None and fresh is None:
                ident = util.new_id("R")
                while ident in state["requests"]:
                    ident = util.new_id("R")
                fresh = {
                    "id": ident, "scenario": scenario, "scope": scope, "project": key,
                    "task": task, "what": what, "command": util.truncate(command, 2000), "fingerprint": mark,
                    "rule": rule, "reason": reason, "origin": origin, "state": "pending",
                    "created": util.iso(util.now()), "decided": "", "via": "", "once": False,
                    "session": session, "tool_use_id": tool_use_id, "notified": False,
                }
                state["requests"][ident] = dict(fresh)
    if grant is not None:
        journal.log("auth.auto", project=project, grant=grant["id"], scenario=scenario, scope=scope, what=what)
        return {"id": "", "scenario": scenario, "scope": scope, "grant": grant["id"]}, "granted"
    if spent is not None:
        journal.log("auth.use", project=project, request=spent["id"], scenario=scenario, scope=scope)
        return spent, "approved"
    if not fresh.pop("_existing", False):
        journal.log("auth.request", project=project, request=fresh["id"], scenario=scenario, scope=scope,
                    origin=origin, task=task, what=what)
        if origin != "native":  # a native prompt is already in front of the human
            title = policy.scenario(scenario).get("title") or scenario
            fresh["notified"] = notify.send(
                "approval", "Approval needed: %s (%s)" % (title, scope),
                "%s\n\nApprove: harness auth approve %s   (or type `approve %s` in the chat)\n"
                "Deny:    harness auth deny %s" % (what, fresh["id"], fresh["id"], fresh["id"]),
                project=project, task=task, request=fresh["id"], urgent=True)
            if fresh["notified"]:
                with _state() as state:
                    if fresh["id"] in state["requests"]:
                        state["requests"][fresh["id"]]["notified"] = True
    return fresh, "pending"


# --- the human's answer -----------------------------------------------------------------------

def decide(request_id: str, approve: bool, via: str, once: bool = False, note: str = "", always: bool = False,
           within: str = "") -> dict:
    """Record the human's answer; may promote a streak into a standing grant.

    ``within`` (a project key) refuses a request that belongs somewhere else: a
    chat answers the questions of the conversation it is typed in.
    """
    outcome = {"request": None, "grant": None, "streak": 0, "threshold": 0}
    with _state() as state:
        _normalise(state)
        request = state["requests"].get(request_id)
        if request is None:
            raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
        if request["state"] != "pending":
            raise util.HarnessError("request %s is already %s" % (request_id, request["state"]))
        if within and request["project"] != within:
            raise util.HarnessError("request %s belongs to %s, not to this project: answer it there, or with "
                                    "`harness auth approve %s` in a terminal" % (
                                        request_id, project_name(request["project"]), request_id))
        key = _key(request["scenario"], request["project"], request["scope"])
        kind = _kind(request.get("origin", ""))
        request["decided"] = util.iso(util.now())
        request["via"] = via
        request["once"] = bool(once)
        if note:
            request["note"] = util.one_line(note, 300)
        if not approve:
            request["state"] = "denied"
            state["streaks"][key] = 0
        else:
            # A native prompt is answered and spent in one step; anything else is
            # approved now and spent when the action is retried.
            request["state"] = "used" if via == "native" else "approved"
            policy = load_policy(None)
            threshold = policy.threshold(request["scenario"]) if kind != "contract" else 0
            streak = int(state["streaks"].get(key) or 0)
            if not once and threshold:
                streak += 1
                state["streaks"][key] = streak
                outcome["streak"], outcome["threshold"] = streak, threshold
            promoted = bool(threshold) and not once and streak >= threshold
            if (promoted or always) and kind != "contract" and policy.mode(request["scenario"]) != DENY:
                grant = {
                    "id": util.new_id("G"), "scenario": request["scenario"], "scope": request["scope"],
                    "project": request["project"], "origin": kind, "created": util.iso(util.now()),
                    "source": "auto" if promoted else "human", "after": streak if promoted else 0,
                    "what": request.get("what", ""),
                    "note": ("after %d approvals in a row" % streak) if promoted else "the human said always",
                    "expires": "", "uses": 0, "last_used": "",
                }
                state["grants"].append(grant)
                state["streaks"][key] = 0
                outcome["grant"] = dict(grant)
        outcome["request"] = dict(request)
    request = outcome["request"]
    journal.log("auth.approve" if approve else "auth.denied", request=request_id, scenario=request["scenario"],
                scope=request["scope"], project_id=request["project"], via=via, once=bool(once))
    if outcome["grant"]:
        grant = outcome["grant"]
        journal.log("auth.promote", grant=grant["id"], scenario=grant["scenario"], scope=grant["scope"],
                    project_id=grant["project"], after=grant["after"], source=grant["source"])
        notify.send(
            "grant", "Standing grant created: %s (%s)" % (grant["scenario"], grant["scope"]),
            "%s, this no longer asks in project %s:\n%s\nRevoke: harness auth revoke %s"
            % (grant["note"].capitalize(), project_name(grant["project"]), grant["what"], grant["id"]))
    return outcome


def withdraw(request_id: str, why: str) -> dict:
    """The asker no longer needs the answer: it took a route that can be undone.

    Anyone may withdraw: it gives authority up, it never takes any. Counts
    towards a standing grant are left as they were.
    """
    why = util.one_line(why or "", 300)
    if len(why) < 8:
        raise util.HarnessError("say what you did instead: --why \"<the route taken, in a sentence>\"")
    with _state() as state:
        _normalise(state)
        request = state["requests"].get(request_id)
        if request is None:
            raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
        if request["state"] not in ("pending", "approved"):
            raise util.HarnessError("request %s is %s: there is nothing to withdraw" % (request_id, request["state"]))
        asked = request["state"] == "pending" and request.get("origin") != "native"
        request["state"] = "withdrawn"
        request["decided"] = util.iso(util.now())
        request["via"] = "asker"
        request["note"] = why
        request = dict(request)
    journal.log("auth.withdraw", request=request_id, scenario=request["scenario"], scope=request["scope"],
                project_id=request["project"], task=request.get("task", ""), why=why)
    if asked:  # the human was asked: tell them the question is gone, so nobody approves a stale one
        notify.send("approval", "No longer needed: %s" % request_id,
                    "%s\n\nWithdrawn — %s" % (request["what"], why), task=request.get("task", ""), request=request_id)
    return request


def confirm_native(tool_use_id: str) -> dict | None:
    """The tool ran after a native prompt: the human said yes there."""
    if not tool_use_id:
        return None
    target = ""
    for request in _read_state()["requests"].values():
        if request.get("tool_use_id") == tool_use_id and request["state"] == "pending":
            target = request["id"]
            break
    if not target:
        return None
    try:
        return decide(target, True, "native")
    except util.HarnessError:
        return None


def settle_native(session: str) -> list:
    """Native prompts of this session that never ran were not approved: reset their streaks."""
    if not session:
        return []
    settled = []
    with _state() as state:
        _normalise(state)
        for request in state["requests"].values():
            if (request.get("origin") == "native" and request.get("session") == session
                    and request["state"] == "pending"):
                request["state"] = "unconfirmed"
                request["decided"] = util.iso(util.now())
                state["streaks"][_key(request["scenario"], request["project"], request["scope"])] = 0
                settled.append(request["id"])
    for ident in settled:
        journal.log("auth.unconfirmed", request=ident)
    return settled


# --- reading ---------------------------------------------------------------------------------

def requests(project=None, states=("pending",)) -> list:
    state = _read_state()
    _normalise(state)
    key = project_key(project) if project is not None else ""
    out = []
    for request in state["requests"].values():
        if states and request["state"] not in states:
            continue
        if key and request["project"] != key:
            continue
        out.append(request)
    return sorted(out, key=lambda item: item.get("created", ""))


def pending(project=None) -> list:
    return requests(project, ("pending",))


def find(project, scenario: str, scope: str, states) -> dict | None:
    """The newest request of this project for one scenario and scope in one of ``states``."""
    found = [request for request in requests(project, states)
             if (request["scenario"], request["scope"]) == (scenario, scope)]
    return found[-1] if found else None


def get_request(request_id: str) -> dict:
    state = _read_state()
    _normalise(state)
    request = state["requests"].get(request_id)
    if request is None:
        raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
    return request


def wait(request_id: str, timeout: dt.timedelta, poll: float = 2.0) -> dict:
    """Block until the human answers or the time is up."""
    deadline = time.monotonic() + max(0.0, timeout.total_seconds())
    while True:
        request = get_request(request_id)
        if request["state"] != "pending" or time.monotonic() >= deadline:
            return request
        time.sleep(min(poll, max(0.1, deadline - time.monotonic())))


def exit_code(request_state: str) -> int:
    if request_state in ("approved", "used", "granted"):
        return EXIT_ALLOW
    if request_state == "pending":
        return EXIT_ASK
    return EXIT_DENY  # denied, unconfirmed, withdrawn, expired: there is no yes to act on


# --- standing grants ------------------------------------------------------------------------------

def grants(project=None) -> list:
    state = _read_state()
    _normalise(state)
    if project is None:
        return list(state["grants"])
    key = project_key(project)
    return [grant for grant in state["grants"]
            if grant.get("project", WILDCARD) in (WILDCARD, key) or key.startswith(grant["project"] + "@")]


def streaks() -> dict:
    return {key: count for key, count in _read_state()["streaks"].items() if count}


def add_grant(scenario: str, scope: str, project_key_: str, note: str = "", expires: str = "",
              like: str = "") -> dict:
    """A standing grant in the human's own words. ``like`` copies exactly what one request asked for."""
    grant = {
        "id": util.new_id("G"), "scenario": scenario, "scope": scope or WILDCARD,
        "project": project_key_ or WILDCARD, "created": util.iso(util.now()), "source": "manual",
        "after": 0, "note": util.one_line(note, 300), "expires": expires, "uses": 0, "last_used": "",
    }
    if like:
        request = get_request(like)
        grant.update({"scenario": request["scenario"], "scope": request["scope"], "project": request["project"],
                      "origin": _kind(request.get("origin", "")), "source": "human", "what": request.get("what", "")})
    policy = load_policy(None)
    if grant["scenario"] not in policy.scenarios:
        raise util.HarnessError("unknown scenario %r (known: %s)" % (
            grant["scenario"], ", ".join(sorted(policy.scenarios))))
    with _state() as state:
        _normalise(state)
        state["grants"].append(grant)
    journal.log("auth.grant", grant=grant["id"], scenario=grant["scenario"], scope=grant["scope"],
                project_id=grant["project"], note=grant["note"])
    return grant


def revoke(grant_id: str) -> dict:
    removed = None
    with _state() as state:
        _normalise(state)
        for grant in state["grants"]:
            if grant["id"] == grant_id:
                removed = grant
        if removed is None:
            raise util.HarnessError("no grant %s (see `harness auth grants`)" % grant_id)
        state["grants"].remove(removed)
        state["streaks"][_key(removed["scenario"], removed["project"], removed["scope"])] = 0
        # "Ask me again" covers an approval that was given under the grant and never used.
        _spend_covered(state, removed, "expired")
    journal.log("auth.revoke", grant=grant_id, scenario=removed["scenario"], scope=removed["scope"])
    return removed


# --- who is answering ---------------------------------------------------------------------------

# Set by agent tools in the shells they run commands in.
_AGENT_MARKERS = ("CLAUDECODE", "CODEX_SANDBOX", "CODEX_SANDBOX_NETWORK_DISABLED", "GEMINI_CLI", "CURSOR_AGENT")


def note_agent(session: str = "", agent: str = "") -> None:
    """Called by a hook: remember which process runs the agent, so a terminal it makes is not taken for the human's."""
    found = lineage.runner()
    if found is None:
        return
    pid, started, name = found
    try:
        known = _read_state()["agents"]
    except util.HarnessError:
        return  # an unreadable ledger approves nothing anyway
    if any(isinstance(entry, dict) and (entry.get("pid"), entry.get("started")) == (pid, started) for entry in known):
        return
    with _state() as state:
        _check(state)
        state["agents"] = [entry for entry in state["agents"]
                           if isinstance(entry, dict) and lineage.alive(entry.get("pid"))][-63:]
        state["agents"].append({"pid": pid, "started": started, "name": name, "agent": agent, "session": session,
                                "noted": util.iso(util.now())})


def agent_origin() -> str:
    """Why this process is an agent's doing and not the human's own, or ''.

    A terminal proves little by itself: ``script``, ``expect`` and a few lines of
    Python all make one.
    """
    for name in _AGENT_MARKERS:
        if os.environ.get(name, "").strip().lower() not in ("", "0", "false"):
            return "this shell was started by an agent tool (%s is set)" % name
    try:
        noted = [entry for entry in _read_state()["agents"] if isinstance(entry, dict)]
    except util.HarnessError:
        return ""
    if not noted:
        return ""
    known = {(entry.get("pid"), entry.get("started")): entry for entry in noted}
    for pid, started, name in lineage.ancestors():
        entry = known.get((pid, started))
        if entry is not None:
            return "this shell was started by an agent session (%s, process %d)" % (entry.get("agent") or name, pid)
    return ""


def relay_channel() -> str:
    """The chat bridge that vouches for this process (``channel:<name>``), or ''.

    A bridge sets ``HARNESS_HUMAN_CHANNEL`` to its name, and counts only when
    the human has listed that name under ``[auth] channels`` in engineer.toml.
    """
    channel = os.environ.get("HARNESS_HUMAN_CHANNEL", "").strip()
    if channel and channel in [str(name) for name in _listed(_settings().get("channels"))]:
        return "channel:" + channel
    return ""


def _at_terminal() -> bool:
    try:
        return bool(sys.stdin is not None and sys.stdin.isatty())
    except (OSError, ValueError, AttributeError):
        return False


def human_channel() -> str:
    """How the human is speaking, or '' when this process cannot be the human.

    The human is at a terminal of their own, or speaks through a chat bridge
    they registered. A process an agent started is neither, whatever it has
    for a terminal.
    """
    channel = relay_channel() or ("tty" if _at_terminal() else "")
    if channel and agent_origin():
        return ""
    return channel


# Lines a human types in the chat to answer a request, e.g. ``approve R-20261217-ab12cd once``.
_CHAT_WORDS = r"^\s*(approve|approved|yes|ok|deny|denied|no|reject|批准|同意|可以|拒绝|不行|不同意)\s+(R-\d{8}-[0-9a-f]{6})"
_CHAT_DECISION = re.compile(
    _CHAT_WORDS + r"(?:\s+(once|always|仅此一次|只这一次|以后都可以|一直可以))?\s*[.。!！]?\s*$",
    re.IGNORECASE | re.MULTILINE)
_CHAT_OPENING = re.compile(_CHAT_WORDS, re.IGNORECASE | re.MULTILINE)  # ... followed by anything else
_YES = {"approve", "approved", "yes", "ok", "批准", "同意", "可以"}
_MODES = {"once": "once", "仅此一次": "once", "只这一次": "once", "always": "always", "以后都可以": "always",
          "一直可以": "always"}


def chat_decisions(text: str) -> tuple:
    """Decisions the human typed: ([(request id, approve?, "" | "once" | "always")], nothing else in the message?).

    A decision counts only as a message of its own. A line that looks like one
    inside a longer text — a pasted log, a quoted transcript — is somebody
    else's words.
    """
    found = []
    for match in _CHAT_DECISION.finditer(text or ""):
        found.append((match.group(2), match.group(1).lower() in _YES, _MODES.get((match.group(3) or "").lower(), "")))
    alone = bool(found) and not _CHAT_DECISION.sub("", text or "").strip()
    if not alone:
        # "approve R-1 and then carry on": told apart from a decision so the human hears that it did not count.
        seen = {ident for ident, _yes, _mode in found}
        found += [(match.group(2), match.group(1).lower() in _YES, "") for match in _CHAT_OPENING.finditer(text or "")
                  if match.group(2) not in seen]
    return found, alone


# --- the engineer's own policy file ------------------------------------------------------------

POLICY_TEMPLATE = """\
# This engineer's authorization policy: an overlay on the built-in one
# (`harness auth policy` prints the result, `harness auth check -- <command>`
# shows how a command is classified).
#
# What can be undone is never asked about. Everything below tunes what cannot.

# Switch a built-in rule off. Keep this line above every [table]: in TOML a key
# belongs to the table written before it.
# disable = ["external-message.chat-webhook"]

# [defaults]
# auto_after = 3            # approvals in a row before a standing grant; 0 = always ask

# Change a scenario: its threshold, or its mode ("ask" | "deny" | "allow").
# [scenario.money]
# auto_after = 0            # money is never automatic here
#
# [scenario.publish]
# mode = "deny"             # this engineer never publishes

# Add a scenario of your own.
# [scenario.customer-data]
# title = "Customer data leaves the database"
# about = "Exports, dumps or queries that copy customer records off the server."

# Add a tripwire. `command` is a regular expression tried on each simple command
# of a line (after `;`, `&&`, `|`, inside `bash -c '...'` and `$(...)`), written
# with one space between words and `sudo`, `env`, `timeout` and the like removed;
# `^` is the start of that simple command. Every tripwire a command trips must be
# covered: by the human's yes, or by a standing grant.
# [[rule]]
# id = "customer-export"
# scenario = "customer-data"
# command = '^mysqldump\\b.*\\bcustomers\\b'
# scope = "export"

# Exempt a case that is safe here: the simple command it matches is never asked about.
# [[rule]]
# id = "staging-webhook-ok"
# decision = "allow"
# command = 'hooks\\.slack\\.com/services/T000/B000/'
"""
