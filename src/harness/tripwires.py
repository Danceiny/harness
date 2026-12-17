"""Tripwires a regular expression cannot express.

Most built-in rules are regular expressions over one simple command (see
``shell.py``). A few questions are not regular-expression questions — "is this
database on another machine?", "is the branch being force-pushed a protected
one?", "is that file a credential?" — and are answered here, by small functions
over the same parsed command.

A detector returns ``None`` (not this) or a ``Hit``: what is targeted, when the
command shows it, and anything beyond the command text that makes two runs
different actions (the contents of the SQL file it feeds in, say).

Nothing here executes the command. The only programs started are ``git`` (to
learn the branch a bare ``git push --force`` would push), and the only files
read are the ones the command itself feeds to a database client.
"""
from __future__ import annotations

import fnmatch
import os
import re
import socket
import subprocess
from urllib.parse import urlsplit

from . import shell

PROTECTED_BRANCHES = ("main", "master", "trunk", "develop", "release", "release/*", "release-*", "prod",
                      "production")
_MAX_READ = 512 * 1024


class Hit:
    __slots__ = ("target", "basis")

    def __init__(self, target: str = "", basis: str = ""):
        self.target, self.basis = target, basis


class Context:
    """What a detector may know beyond the command: where it runs, and what this engineer protects."""

    def __init__(self, cwd: str = "", root: str = "", protected=PROTECTED_BRANCHES):
        self.cwd, self.root = cwd, root
        self.protected = tuple(protected) or PROTECTED_BRANCHES
        self._git: dict = {}

    def where(self, segment) -> str:
        """The place a command acts on, as part of its identity: the same words elsewhere are another action."""
        if segment.remote:
            return "@" + segment.remote
        place = segment.cwd or self.cwd
        if not place:
            return "?"
        try:
            place = os.path.realpath(place)
            root = os.path.realpath(self.root) if self.root else ""
        except (OSError, ValueError):
            return place
        if root and (place == root or place.startswith(root + os.sep)):
            return os.path.relpath(place, root)
        return place

    def git(self, directory: str, *args: str) -> str:
        key = (directory,) + args
        if key not in self._git:
            try:
                proc = subprocess.run(["git", "-C", directory or "."] + list(args), stdout=subprocess.PIPE,
                                      stderr=subprocess.DEVNULL, timeout=3)
                self._git[key] = proc.stdout.decode("utf-8", "replace").strip() if proc.returncode == 0 else ""
            except (OSError, subprocess.TimeoutExpired):
                self._git[key] = ""
        return self._git[key]

    def is_protected(self, branch: str, directory: str) -> bool:
        if any(fnmatch.fnmatchcase(branch, pattern) for pattern in self.protected):
            return True
        if not directory:
            return False
        default = self.git(directory, "symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD")
        return bool(default) and default.split("/", 1)[-1] == branch


# --- git ---------------------------------------------------------------------------------------

_GIT_VALUED = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--super-prefix",
               "--config-env"}
_PUSH_VALUED = {"-o", "--push-option", "--repo", "--receive-pack", "--exec"}


def git_command(segment) -> tuple:
    """(subcommand, its arguments, the directory it acts in) — ('', [], '') when this is not git."""
    if segment.name != "git":
        return "", [], ""
    words, directory, index = segment.args, segment.cwd, 0
    while index < len(words):
        word = words[index]
        if word == "-C" and index + 1 < len(words):
            target = shell.expand(words[index + 1], segment.variables)
            directory = target if os.path.isabs(target) else (os.path.join(directory, target) if directory else "")
            index += 2
        elif word in _GIT_VALUED:
            index += 2
        elif word.startswith("-"):
            index += 1
        else:
            return word, words[index + 1:], directory
    return "", [], directory


def _pushed(segment, context) -> list:
    """What a ``git push`` does to branches: [(branch, forced, deleted)]; ``*`` stands for every branch."""
    command, args, directory = git_command(segment)
    if command != "push":
        return []
    force = delete = everything = False
    positional: list = []
    index = 0
    while index < len(args):
        word = args[index]
        if word == "--":
            positional += args[index + 1:]
            break
        if word in _PUSH_VALUED:
            index += 2
            continue
        if word.startswith("--"):
            if word in ("--force", "--mirror") or word.startswith("--force-with-lease"):
                force = True
            if word in ("--delete", "--mirror", "--prune"):
                delete = True
            if word in ("--all", "--mirror", "--branches"):
                everything = True
        elif word.startswith("-") and len(word) > 1:
            force = force or "f" in word[1:]
            delete = delete or "d" in word[1:]
        else:
            positional.append(word)
        index += 1
    if not (force or delete or any(spec.startswith(("+", ":")) for spec in positional[1:])):
        return []

    def current() -> str:
        if segment.remote or not directory:
            return "?"  # another machine, or a directory the line does not name: assume the worst
        return context.git(directory, "symbolic-ref", "--short", "-q", "HEAD")

    found: list = []
    specs = positional[1:]
    if not specs:
        found.append(("*" if everything else current(), force, delete))
    skip = False
    for spec in specs:
        if skip or spec == "tag":
            skip = spec == "tag"
            continue
        forced = force or spec.startswith("+")
        spec = spec.lstrip("+")
        removed = delete or spec.startswith(":")
        source, _, destination = spec.partition(":")
        name = destination or source
        if name.startswith("refs/tags/"):
            continue
        name = name[len("refs/heads/"):] if name.startswith("refs/heads/") else name
        if name in ("HEAD", "@"):
            name = current()
        if name:
            found.append((name, forced, removed))
    return [(name, forced, removed, directory) for name, forced, removed in found]


def _push_hit(segment, context, want_delete: bool):
    for name, forced, removed, directory in _pushed(segment, context):
        if removed != want_delete or not (forced or removed):
            continue
        if name in ("*", "?") or context.is_protected(name, "" if segment.remote else directory):
            return Hit({"*": "every-branch", "?": "current-branch"}.get(name, name))
    return None


def git_force_push(segment, context):
    """A force-push that rewrites a protected branch."""
    return _push_hit(segment, context, False)


def git_delete_branch(segment, context):
    """A push that deletes a protected branch on the remote."""
    return _push_hit(segment, context, True)


# --- filesystem --------------------------------------------------------------------------------

_SYSTEM_DIRS = {"/", "/etc", "/usr", "/var", "/bin", "/sbin", "/lib", "/opt", "/home", "/Users", "/System",
                "/Library", "/Applications", "/private", "/boot", "/root", "/srv", "/mnt", "/Volumes"}


def _wide(word: str, segment) -> str:
    """'~', '/' or a system directory when ``word`` names one of them (or everything inside it), else ''."""
    value = shell.expand(word, segment.variables)
    if not value or "$" in value or "`" in value:
        return ""
    value = re.sub(r"(?:/\.?\*|/\.)+$", "", value) or "/"   # dir/* and dir/.* are the directory's contents
    if value in ("*", ".*"):
        value = "."
    if not os.path.isabs(value):
        if not segment.cwd:
            return ""
        value = os.path.join(segment.cwd, value)
    home = os.environ.get("HOME") or os.path.expanduser("~")
    try:
        candidates = {os.path.normpath(value), os.path.realpath(value)}
        homes = {os.path.normpath(home), os.path.realpath(home)}
    except (OSError, ValueError):
        return ""
    for path in candidates:
        if path in homes:
            return "~"
        if path in _SYSTEM_DIRS or any(one.startswith(path.rstrip("/") + "/") for one in homes):
            return path
    return ""


def rm_root(segment, context):
    """A recursive delete of the filesystem root, a system directory, the home directory or its parents."""
    args = segment.args
    if segment.name == "rm":
        recursive, operands, literal = False, [], False
        for word in args:
            if literal or not word.startswith("-") or word == "-":
                operands.append(word)
            elif word == "--":
                literal = True
            elif word.startswith("--"):
                recursive = recursive or word == "--recursive"
            else:
                recursive = recursive or "r" in word or "R" in word
        if not recursive:
            return None
    elif segment.name == "find" and "-delete" in args:
        operands = []
        for word in args:
            if word.startswith(("-", "(", "!")):
                break
            operands.append(word)
        operands = operands or ["."]
    else:
        return None
    for word in operands:
        wide = _wide(word, segment)
        if wide:
            return Hit(wide)
    return None


# --- databases ---------------------------------------------------------------------------------

_SQL_CLIENTS = {"mysql", "mariadb", "mycli", "psql", "pgcli", "clickhouse-client", "clickhouse", "mysqladmin",
                "dropdb", "mongosh", "mongo"}
_DESTROYS = re.compile(
    r"\b(?:drop\s+(?:database|schema|table|view|materialized\s+view|index|collection|user|role|keyspace)\b"
    r"|truncate\s+(?:table\s+)?[\w`\"\[]"
    r"|delete\s+from\s+[\w`\".\[\]]+\s*(?:;|$))"
    r"|\bdropDatabase\s*\(|\.drop\s*\(\s*\)|\.deleteMany\s*\(\s*\{\s*\}\s*\)", re.I)
_FLUSHES = re.compile(r"\bflush(?:all|db)\b", re.I)
_INDIRECT = ("--login-path", "--defaults-file", "--defaults-extra-file", "--defaults-group-suffix")
_HOST_VARIABLES = ("PGHOST", "PGHOSTADDR", "MYSQL_HOST", "CLICKHOUSE_HOST")
_LOCAL_NAMES = {"localhost", "localhost.localdomain", "::1", "0.0.0.0", "host.docker.internal", "ip6-localhost"}


def is_local(host: str) -> bool:
    name = host.strip("[]").lower()
    if not name or name.startswith("/"):  # empty, or a socket path
        return True
    if name in _LOCAL_NAMES or name.startswith("127.") or name.endswith(".localhost"):
        return True
    try:
        return name == socket.gethostname().lower()
    except OSError:
        return False


def _server(segment) -> str:
    """The server a database client talks to: a host, '?' when the line hides it, '' when it is this machine."""
    host, args = "", segment.args
    for index, word in enumerate(args):
        if word in ("-h", "--host") and index + 1 < len(args):
            host = args[index + 1]
        elif word.startswith("--host="):
            host = word[len("--host="):]
        elif word.startswith("-h") and len(word) > 2 and not word.startswith("--"):
            host = word[2:]
        elif word in ("-u", "--uri") and segment.name == "redis-cli" and index + 1 < len(args):
            host = urlsplit(args[index + 1]).hostname or host
        elif word.startswith(_INDIRECT) or word.startswith("service="):
            host = host or "?"
        elif re.match(r"^[a-z][a-z0-9+.-]*://", word):
            host = urlsplit(word).hostname or host
        elif "host=" in word or "hostaddr=" in word:  # a libpq connection string
            match = re.search(r"(?:^|\s)host(?:addr)?=([^\s'\"]+)", word)
            host = match.group(1) if match else host
        elif word.startswith("$") and not word.startswith("$("):
            host = host or "?"  # `psql "$DATABASE_URL"`: where it points is not on the line
    if not host:
        for name in _HOST_VARIABLES:
            if segment.env.get(name):
                host = segment.env[name]
        if segment.env.get("PGSERVICE") or segment.env.get("DATABASE_URL"):
            host = host or "?"
    if segment.remote:
        return segment.remote if (not host or is_local(host)) else "%s/%s" % (segment.remote, host)
    return "" if (host != "?" and is_local(host)) else host


def _contents(names, segment) -> list:
    """What is in the files a command names, as far as they can be read here (regular files, not too big)."""
    out: list = []
    if segment.remote:
        return out  # another machine's files
    for name in list(names)[:4]:
        path = shell.resolve(name, segment)
        try:
            if path and os.path.isfile(path) and os.path.getsize(path) <= _MAX_READ:
                with open(path, "r", encoding="utf-8", errors="replace") as handle:
                    out.append(handle.read())
        except OSError:
            continue
    return out


def fed_text(segment) -> str:
    """The contents of the files a command is fed on standard input (`< file`, `cat file |`)."""
    return "\0".join(_contents(segment.inputs, segment)) if segment.inputs else ""


def _fed(segment, flags=()) -> tuple:
    """(text, digest basis) of what a client is told to run: its arguments, its input, the files it is fed."""
    files = list(segment.inputs)
    args = segment.args
    for index, word in enumerate(args):
        if word in flags and index + 1 < len(args):
            files.append(args[index + 1])
        else:
            for flag in flags:
                if flag.startswith("--") and word.startswith(flag + "="):
                    files.append(word[len(flag) + 1:])
    contents = _contents(files, segment)
    return "\n".join(["\n".join(args), segment.stdin] + contents), "\0".join(contents)


def sql_destructive(segment, context):
    """DROP, TRUNCATE or an unfiltered DELETE sent to a database that is not on this machine."""
    name = segment.name
    if name not in _SQL_CLIENTS or (name == "clickhouse" and "client" not in segment.args[:1]):
        return None
    server = _server(segment)
    if not server:
        return None
    text, basis = _fed(segment, ("-f", "--file", "--queries-file"))
    if name == "dropdb" or (name == "mysqladmin" and "drop" in segment.args) or _DESTROYS.search(text):
        return Hit(server, basis)
    return None


def redis_flush(segment, context):
    """FLUSHALL or FLUSHDB sent to a Redis that is not on this machine."""
    if segment.name != "redis-cli":
        return None
    server = _server(segment)
    if not server:
        return None
    text, basis = _fed(segment)
    return Hit(server, basis) if _FLUSHES.search(text) else None


# --- secrets -----------------------------------------------------------------------------------

_SECRET = re.compile(
    r"(?:^|/)(?:\.env(?:\.(?!example$|sample$|template$|dist$|defaults$)[\w.-]+)?"
    r"|id_(?:rsa|dsa|ecdsa|ed25519)|[^/]*\.(?:pem|key|p12|pfx|keystore|jks)|\.npmrc|\.netrc|\.pypirc"
    r"|\.git-credentials|credentials\.json|kubeconfig|secrets?\.(?:ya?ml|json|toml)"
    r"|service[-_]account[^/]*\.json|\.aws/credentials|\.kube/config|\.docker/config\.json)$")
_CURL_UPLOADS = {"-d", "--data", "--data-binary", "--data-ascii", "--data-urlencode", "-F", "--form", "-T",
                 "--upload-file", "--json"}
_COPIERS = {"scp", "rsync", "sftp"}
_STORES = {"aws": ("s3://",), "gsutil": ("gs://",), "s3cmd": ("s3://",), "rclone": (":",), "az": ("",)}


def is_secret(path: str) -> bool:
    return bool(_SECRET.search(path.rstrip("/"))) and not path.endswith(".pub")


def _file_of(value: str) -> str:
    """The file a curl data argument reads: ``@file``, ``name=@file``, ``name@file``, ``name=<file``."""
    for marker in ("=@", "=<", "@"):
        if marker in value:
            return value.split(marker, 1)[1].split(";", 1)[0]
    return ""


def secret_upload(segment, context):
    """A credentials file sent to another machine."""
    name, args = segment.name, segment.args
    sent: list = []
    if name == "curl":
        reads_stdin = False
        for index, word in enumerate(args):
            value = ""
            if word in _CURL_UPLOADS and index + 1 < len(args):
                value = args[index + 1] if word in ("-T", "--upload-file") else _file_of(args[index + 1])
            elif word.startswith("--") and "=" in word and word.split("=", 1)[0] in _CURL_UPLOADS:
                value = word.split("=", 1)[1]
                value = value if word.startswith("--upload-file") else _file_of(value)
            elif word[:2] in ("-d", "-F", "-T") and len(word) > 2 and not word.startswith("--"):
                value = word[2:] if word[:2] == "-T" else _file_of(word[2:])
            if value == "-":
                reads_stdin = True
            elif value:
                sent.append(value)
        if reads_stdin:
            sent += segment.inputs
    elif name == "wget":
        sent = [word.split("=", 1)[1] for word in args if word.startswith(("--post-file=", "--body-file="))]
    elif name in _COPIERS:
        operands = [word for word in args if not word.startswith("-")]
        if operands and ":" in operands[-1]:
            sent = [word for word in operands[:-1] if ":" not in word]
    elif name == "gh" and args[:2] in (["gist", "create"], ["release", "upload"]):
        sent = [word for word in args[2:] if not word.startswith("-")]
    elif name in _STORES and any(word.startswith(_STORES[name]) and word != "" for word in args if name != "az"):
        sent = [word for word in args if not word.startswith("-") and "://" not in word]
    elif name == "az" and "upload" in args:
        sent = [args[index + 1] for index, word in enumerate(args[:-1]) if word in ("--file", "-f")]
    elif name in ("nc", "ncat", "netcat"):
        sent = list(segment.inputs)
    for path in sent:
        if is_secret(shell.expand(path, segment.variables)):
            return Hit()
    return None


# --- money -------------------------------------------------------------------------------------

_LIVE_KEY = re.compile(r"\b[sr]k_live_[0-9A-Za-z]{10,}")
_TEXT_TOOLS = {"echo", "printf", "grep", "egrep", "fgrep", "rg", "ag", "cat", "sed", "awk", "git", "test", "[",
               "wc", "diff", "head", "tail", "less", "ls", "harness"}


def live_payment_key(segment, context):
    """A live payment key handed to a program: that call can move real money."""
    if segment.name in _TEXT_TOOLS:
        return None
    return Hit() if _LIVE_KEY.search(segment.full) or _LIVE_KEY.search(segment.stdin) else None


DETECTORS = {
    "git-force-push": git_force_push,
    "git-delete-branch": git_delete_branch,
    "rm-root": rm_root,
    "sql-destructive": sql_destructive,
    "redis-flush": redis_flush,
    "secret-upload": secret_upload,
    "live-payment-key": live_payment_key,
}
