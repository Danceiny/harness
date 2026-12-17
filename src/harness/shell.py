"""Reading a shell command line the way a careful reviewer does.

The authorization gate has to tell ``npm publish`` from ``git commit -m "fix the
npm publish step"``, and it still has to see the publish inside ``bash -c '…'``,
``sudo …``, ``$( … )`` or ``ssh host '…'``. So a command line is split into the
*simple commands* it will run: each with its words (quotes removed), the
variables set for it, its redirections, what is fed to its standard input, the
directory it runs in and the machine it runs on.

This is a reader, not a shell. Nothing is executed, and nothing is expanded
beyond ``~``, ``$HOME`` and variables the line sets itself. Constructs it does
not know stay plain words, and it never raises: text it cannot read comes back
as one opaque command.
"""
from __future__ import annotations

import os
import re

MAX_DEPTH = 6  # a substitution inside `bash -c` inside `ssh` ...: deeper than anyone writes by hand

_ASSIGN = re.compile(r"^([A-Za-z_][A-Za-z0-9_]*)=(.*)$", re.S)
_PLAIN = re.compile(r"^[A-Za-z0-9_@%+=:,./~^\[\]{}*?!$-]+$")
_VARIABLE = re.compile(r"\$(?:\{([A-Za-z_][A-Za-z0-9_]*)\}|([A-Za-z_][A-Za-z0-9_]*))")
_RUN = re.compile(r"[^\\'\"$`<>&|;()#\s]+")       # characters that mean nothing to the shell
_QUOTED_RUN = re.compile(r"[^\"\\$`]+")
_REDIRECTS = ("<<<", "<<-", "<<", "<>", "<&", "<", "&>>", "&>", ">>", ">&", ">|", ">")
_SHELLS = {"bash", "sh", "zsh", "dash", "ksh", "ash", "fish"}
_SKIP_WORDS = {"if", "then", "else", "elif", "while", "until", "do", "!", "{"}
_DROP_WORDS = {"for", "select", "case", "function", "fi", "done", "esac", "}", "in"}

# Programs that run another program: name -> (short options that take a value, words to skip before the command).
_WRAPPERS = {
    "sudo": ("ugCDhprtTU", 0), "doas": ("uC", 0), "command": ("", 0), "builtin": ("", 0), "exec": ("a", 0),
    "time": ("fo", 0),
    "nohup": ("", 0), "nice": ("n", 0), "ionice": ("cnp", 0), "stdbuf": ("ioe", 0), "setsid": ("", 0),
    "timeout": ("sk", 1), "gtimeout": ("sk", 1), "caffeinate": ("tw", 0), "unbuffer": ("", 0),
    "chronic": ("", 0), "taskset": ("", 1), "env": ("uCS", 0), "xargs": ("EIiLlnPsda", 0),
    "npx": ("pc", 0), "pnpx": ("pc", 0), "bunx": ("", 0), "uvx": ("", 0), "noglob": ("", 0), "nocorrect": ("", 0),
}
_LONG_VALUED = {"--user", "--group", "--signal", "--kill-after", "--package", "--chdir", "--unset", "--max-args",
                "--max-procs", "--delimiter", "--replace", "--with", "--from", "--python", "--env-file"}
# `<runner> <verb> [options] [--] command ...`
_RUNNERS = {
    ("pnpm", "exec"), ("pnpm", "dlx"), ("yarn", "dlx"), ("yarn", "exec"), ("uv", "run"), ("poetry", "run"),
    ("pipenv", "run"), ("pipx", "run"), ("bundle", "exec"), ("mise", "exec"), ("mise", "x"), ("op", "run"),
    ("doppler", "run"), ("dotenv", "run"), ("hatch", "run"), ("pdm", "run"), ("rye", "run"), ("conda", "run"),
    ("aws-vault", "exec"), ("direnv", "exec"),
}
_SSH_VALUED = "bcDEeFIiJLlmOopQRSWw"
# Programs that take a command line as the value of an option.
_SCRIPT_FLAGS = {"su": ("-c", "--command"), "runuser": ("-c", "--command"), "script": ("-c",), "flock": ("-c",),
                 "nix-shell": ("--run", "--command")}


class Segment:
    """One simple command the line will run."""

    __slots__ = ("words", "program", "env", "redirects", "stdin", "inputs", "remote", "cwd", "variables", "_text")

    def __init__(self, words, program="", env=None, redirects=(), stdin="", inputs=(), remote="", cwd="",
                 variables=None):
        self.words = list(words)            # the command's words, quotes removed; words[0] is the program's name
        self.program = program              # the program as it was written (a path, when one was given)
        self.env = dict(env or {})          # NAME=value set for this command only
        self.redirects = list(redirects)    # (operator, target)
        self.stdin = stdin                  # text fed to it: here-documents, here-strings, an `echo` before a pipe
        self.inputs = list(inputs)          # files fed to it (`< file`, `cat file |`), as written
        self.remote = remote                # where it runs when that is another machine (`ssh host`), else ''
        self.cwd = cwd                      # the directory it runs in, '' when the line does not say
        self.variables = dict(variables or {})
        self._text = None

    @property
    def name(self) -> str:
        return self.words[0] if self.words else ""

    @property
    def args(self) -> list:
        return self.words[1:]

    @property
    def text(self) -> str:
        """The command written out: one space between words, quotes only where a word needs them."""
        if self._text is None:
            parts = [quote(word) for word in self.words]
            for operator, target in self.redirects:
                parts.append(operator if operator.startswith("<<") and not operator == "<<<"
                             else "%s %s" % (operator, quote(target)))
            self._text = " ".join(parts)
        return self._text

    @property
    def full(self) -> str:
        """``text`` with the variables set for the command in front, as they were written."""
        prefix = " ".join("%s=%s" % (name, quote(value)) for name, value in self.env.items())
        return (prefix + " " + self.text) if prefix else self.text

    def __repr__(self) -> str:  # pragma: no cover - for failing assertions
        return "Segment(%r%s)" % (self.full, (" @" + self.remote) if self.remote else "")


def quote(word: str) -> str:
    if _PLAIN.match(word):
        return word
    return "'" + word.replace("'", "'\\''") + "'"


def expand(word: str, variables=None) -> str:
    """``~``, ``$HOME`` and the variables the line set itself, written out; anything else stays as written."""
    home = os.environ.get("HOME") or os.path.expanduser("~")
    if word == "~" or word.startswith("~/"):
        word = home + word[1:]

    def lookup(match) -> str:
        name = match.group(1) or match.group(2)
        if variables and name in variables:
            return variables[name]
        if name == "HOME":
            return home
        if name in ("TMPDIR", "USER", "XDG_CONFIG_HOME") and os.environ.get(name):
            return os.environ[name]
        return match.group(0)

    return _VARIABLE.sub(lookup, word) if "$" in word else word


def resolve(word: str, segment) -> str:
    """The absolute path a word names for this command, symlinks resolved; '' when the line does not say."""
    value = expand(word, segment.variables)
    if not value or "$" in value or "`" in value:
        return ""
    if not os.path.isabs(value):
        if not segment.cwd:
            return ""
        value = os.path.join(segment.cwd, value)
    try:
        return os.path.realpath(value)
    except (OSError, ValueError):
        return ""


def parse(command: str, cwd: str = "", variables=None) -> list:
    """Every simple command ``command`` will run, in the order written, nested ones included."""
    out: list = []
    scope = _Scope(cwd or "", dict(variables or {}), "")
    try:
        _read(command or "", scope, out, 0)
    except Exception:  # a reader that cannot read must not take the gate down: fall back to plain words
        words = (command or "").split()
        return [Segment([os.path.basename(words[0])] + words[1:], words[0], cwd=cwd or "")] if words else []
    return out


# --- lexing ------------------------------------------------------------------------------------

class _Word:
    __slots__ = ("value", "subs", "bare")

    def __init__(self, value: str, subs: list, bare: bool):
        self.value, self.subs, self.bare = value, subs, bare  # bare: written without any quoting


def _closing(text: str, start: int) -> int:
    """Index of the parenthesis that closes the one at ``start`` (``len(text)`` when it is never closed)."""
    depth, i, n = 0, start, len(text)
    while i < n:
        char = text[i]
        if char == "\\":
            i += 2
            continue
        if char == "'":
            end = text.find("'", i + 1)
            i = n if end < 0 else end + 1
            continue
        if char == '"':
            i += 1
            while i < n and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            i += 1
            continue
        if char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return n


def _until(text: str, start: int, stop: str) -> int:
    """Index of the next unescaped ``stop`` character (``len(text)`` when there is none)."""
    i, n = start, len(text)
    while i < n:
        if text[i] == "\\":
            i += 2
            continue
        if text[i] == stop:
            return i
        i += 1
    return n


_ANSI = {"n": "\n", "t": "\t", "r": "\r", "\\": "\\", "'": "'", '"': '"', "a": "\a", "e": "\x1b", "0": "\0"}


def _ansi(text: str) -> str:
    return re.sub(r"\\(.)", lambda match: _ANSI.get(match.group(1), "\\" + match.group(1)), text, flags=re.S)


def _lex(text: str) -> list:
    """Words, operators and redirections. A redirection is ``["redir", operator, body]``."""
    tokens: list = []
    parts: list = []
    subs: list = []
    opened, bare = False, True
    heredocs: list = []  # indexes of `<<` tokens whose bodies start after the next line break
    i, n = 0, len(text)

    def flush() -> None:
        nonlocal opened, bare
        if opened:
            tokens.append(_Word("".join(parts), list(subs), bare))
            del parts[:]
            del subs[:]
            opened, bare = False, True

    while i < n:
        run = _RUN.match(text, i)
        if run:
            parts.append(run.group())
            opened = True
            i = run.end()
            continue
        char = text[i]
        if char == "\\":
            if i + 1 >= n:
                i += 1
            elif text[i + 1] == "\n":
                i += 2  # a continued line
            else:
                parts.append(text[i + 1])
                opened, bare = True, False
                i += 2
        elif char == "'":
            end = text.find("'", i + 1)
            end = n if end < 0 else end
            parts.append(text[i + 1:end])
            opened, bare = True, False
            i = end + 1
        elif char == '"':
            i += 1
            while i < n and text[i] != '"':
                run = _QUOTED_RUN.match(text, i)
                if run:
                    parts.append(run.group())
                    i = run.end()
                elif text[i] == "\\":
                    following = text[i + 1:i + 2]
                    if following != "\n":
                        parts.append(following if following in '$`"\\' else "\\" + following)
                    i += 2
                elif text.startswith("$(", i) and not text.startswith("$((", i):
                    end = _closing(text, i + 1)
                    subs.append(text[i + 2:end])
                    parts.append(text[i:end + 1])
                    i = end + 1
                elif text[i] == "`":
                    end = _until(text, i + 1, "`")
                    subs.append(text[i + 1:end])
                    parts.append(text[i:end + 1])
                    i = end + 1
                else:
                    parts.append(text[i])
                    i += 1
            opened, bare = True, False
            i += 1
        elif char == "$":
            if text.startswith("$'", i):
                end = _until(text, i + 2, "'")
                parts.append(_ansi(text[i + 2:end]))
                opened, bare = True, False
                i = end + 1
            elif text.startswith("$((", i):
                end = _closing(text, i + 1)
                parts.append(text[i:end + 1])
                opened = True
                i = end + 1
            elif text.startswith("$(", i):
                end = _closing(text, i + 1)
                subs.append(text[i + 2:end])
                parts.append(text[i:end + 1])
                opened = True
                i = end + 1
            elif text.startswith("${", i):
                end = text.find("}", i)
                end = n - 1 if end < 0 else end
                parts.append(text[i:end + 1])
                opened = True
                i = end + 1
            else:
                parts.append("$")
                opened = True
                i += 1
        elif char == "`":
            end = _until(text, i + 1, "`")
            subs.append(text[i + 1:end].replace("\\`", "`"))
            parts.append(text[i:end + 1])
            opened = True
            i = end + 1
        elif char in "<>" and text[i + 1:i + 2] == "(":
            end = _closing(text, i + 1)  # process substitution
            subs.append(text[i + 2:end])
            parts.append(text[i:end + 1])
            opened = True
            i = end + 1
        elif char in " \t\r":
            flush()
            i += 1
        elif char == "\n":
            flush()
            tokens.append(("op", ";"))
            i += 1
            for index in heredocs:
                i = _heredoc(text, i, tokens, index)
            del heredocs[:]
        elif char == "#":
            if opened:
                parts.append(char)
                i += 1
            else:
                end = text.find("\n", i)
                i = n if end < 0 else end
        elif char in "<>" or text.startswith("&>", i):
            if opened and bare and "".join(parts).isdigit():
                del parts[:]  # a file descriptor number: part of the redirection, not a word
                opened = False
            else:
                flush()
            operator = next(candidate for candidate in _REDIRECTS if text.startswith(candidate, i))
            if operator in ("<<", "<<-"):
                heredocs.append(len(tokens))
            tokens.append(["redir", operator, ""])
            i += len(operator)
        elif char == "&":
            flush()
            double = text.startswith("&&", i)
            tokens.append(("op", "&&" if double else "&"))
            i += 2 if double else 1
        elif char == "|":
            flush()
            if text.startswith("||", i):
                tokens.append(("op", "||"))
                i += 2
            else:
                tokens.append(("op", "|"))
                i += 2 if text.startswith("|&", i) else 1
        elif char == ";":
            flush()
            tokens.append(("op", ";"))
            i += 2 if text.startswith(";;", i) else 1
        else:  # ( or )
            flush()
            tokens.append(("op", char))
            i += 1
    flush()
    return tokens


def _heredoc(text: str, start: int, tokens: list, index: int) -> int:
    """Read the body of the here-document whose ``<<`` is ``tokens[index]``; returns where reading goes on."""
    token = tokens[index]
    word = tokens[index + 1] if index + 1 < len(tokens) and isinstance(tokens[index + 1], _Word) else None
    delimiter = word.value if word is not None else ""
    strip = token[1] == "<<-"
    position, n = start, len(text)
    while position <= n:
        end = text.find("\n", position)
        line = text[position:n if end < 0 else end]
        if (line.lstrip("\t") if strip else line) == delimiter:
            token[2] = text[start:position]
            return n if end < 0 else end + 1
        if end < 0:
            break
        position = end + 1
    token[2] = text[start:]
    return n


# --- reading -----------------------------------------------------------------------------------

class _Scope:
    __slots__ = ("cwd", "variables", "remote")

    def __init__(self, cwd: str, variables: dict, remote: str):
        self.cwd, self.variables, self.remote = cwd, variables, remote

    def child(self, remote=None):
        if remote is None:
            return _Scope(self.cwd, dict(self.variables), self.remote)
        return _Scope("", dict(self.variables), remote)  # another machine: its directories are not ours


def _read(text: str, scope: _Scope, out: list, depth: int) -> None:
    tokens = _lex(text)
    words: list = []
    redirects: list = []
    piped, previous, saved = False, [], []
    pending = None  # a redirection waiting for its target word

    def finish(next_piped: bool) -> None:
        nonlocal words, redirects, piped, previous
        if words or redirects:
            given, files = _produced(previous) if piped else ("", [])
            previous = _simple(words, redirects, scope, out, depth, given, files)
        elif not next_piped:
            previous = []
        words, redirects, piped = [], [], next_piped

    for token in tokens:
        if isinstance(token, _Word):
            if pending is not None:
                pending[1] = token
                pending = None
            else:
                words.append(token)
        elif token[0] == "redir":
            pending = [token, None]
            redirects.append(pending)
        else:
            pending = None
            operator = token[1]
            finish(operator == "|")
            if operator == "(":
                saved.append(scope.cwd)
            elif operator == ")" and saved:
                scope.cwd = saved.pop()
    finish(False)


def _produced(previous: list) -> tuple:
    """What the command before a pipe writes into it, as far as the line shows: (text, files)."""
    if not previous:
        return "", []
    segment = previous[-1]
    if segment.name in ("echo", "printf"):
        return " ".join(segment.args), []
    if segment.name == "cat":
        if segment.stdin:
            return segment.stdin, []
        return "", [word for word in segment.args if not word.startswith("-")]
    return "", []


def _simple(words: list, redirects: list, scope: _Scope, out: list, depth: int, feed: str, files: list) -> list:
    """One simple command as written -> the segments it stands for (nested commands first)."""
    nested = [sub for word in words for sub in word.subs]
    nested += [sub for _token, word in redirects if word is not None for sub in word.subs]
    if depth < MAX_DEPTH:
        for sub in nested:
            _read(sub, scope.child(), out, depth + 1)
    env: dict = {}
    index = 0
    while index < len(words):
        match = _ASSIGN.match(words[index].value)
        if not match:
            break
        env[match.group(1)] = expand(match.group(2), scope.variables)
        index += 1
    values = [word.value for word in words[index:]]
    stdin, inputs, targets = feed, list(files), []
    for token, word in redirects:
        operator, target = token[1], (word.value if word is not None else "")
        if operator in ("<<", "<<-"):
            stdin += token[2]
        elif operator == "<<<":
            stdin += target
        elif operator == "<":
            inputs.append(target)
        targets.append((operator, target))
    if not values:
        scope.variables.update(env)  # NAME=value on its own holds for the commands after it
        if targets:
            segment = Segment([], "", env, targets, stdin, inputs, scope.remote, scope.cwd, scope.variables)
            out.append(segment)
            return [segment]
        return []
    return _command(values, env, targets, stdin, inputs, scope, out, depth)


def _options_end(values: list, valued: str, positionals: int, env=None) -> list:
    """``values`` after a wrapper's own options (and ``positionals`` leading words): the command it runs."""
    index, n = 0, len(values)
    while index < n:
        word = values[index]
        if word == "--":
            index += 1
            break
        if env is not None and _ASSIGN.match(word):
            match = _ASSIGN.match(word)
            env[match.group(1)] = match.group(2)
            index += 1
            continue
        if not word.startswith("-") or word == "-":
            break
        if word.startswith("--"):
            index += 2 if ("=" not in word and word in _LONG_VALUED) else 1
            continue
        if len(word) == 2:
            index += 2 if word[1] in valued else 1
        else:  # bundled: `-uroot` carries its value, `-Hu root` takes the next word
            index += 2 if (word[1] not in valued and word[-1] in valued) else 1
    return values[index + positionals:] if positionals else values[index:]


def _command(values: list, env: dict, redirects: list, stdin: str, inputs: list, scope: _Scope, out: list,
             depth: int) -> list:
    made: list = []

    def emit(words: list, program: str) -> Segment:
        segment = Segment(words, program, env, redirects, stdin, inputs, scope.remote, scope.cwd, scope.variables)
        out.append(segment)
        made.append(segment)
        return segment

    def nested(text: str, remote=None) -> None:
        if depth < MAX_DEPTH and text.strip():
            _read(text, scope.child(remote), out, depth + 1)

    while values:
        while values and values[0] in _SKIP_WORDS:
            values = values[1:]
        if not values or values[0] in _DROP_WORDS:
            return made
        program = values[0]
        name = os.path.basename(program) or program
        rest = values[1:]

        if name in _WRAPPERS:
            valued, positionals = _WRAPPERS[name]
            if name == "env" and "-S" in rest[:3]:  # env -S 'a b c': the string is the command line
                emit([name] + rest, program)
                nested(" ".join(rest[rest.index("-S") + 1:]))
                return made
            inner = _options_end(rest, valued, positionals, env if name == "env" else None)
            if not inner:
                emit([name] + rest, program)
                return made
            values = inner
            continue
        if len(values) > 2 and (name, values[1]) in _RUNNERS:
            inner = values[2:]
            inner = inner[inner.index("--") + 1:] if "--" in inner else _options_end(inner, "", 0)
            if name in ("aws-vault", "direnv") and "--" not in values and inner:
                inner = inner[1:]  # the profile or directory comes first
            if inner:
                values = inner
                continue
        if re.match(r"^python[\d.]*$", name) and "-m" in rest and "-c" not in rest[:rest.index("-m")]:
            values = rest[rest.index("-m") + 1:]  # `python -m twine upload` is `twine upload`
            if values:
                continue
            return made

        emit([name] + rest, program)
        if name in _SHELLS:
            script = _shell_script(rest)
            if script:
                nested(script)
            elif stdin and not any(not word.startswith("-") for word in rest):
                nested(stdin)  # `bash <<EOF` and `echo '...' | sh`: the input is the script
        elif name in _SCRIPT_FLAGS:
            for flag in _SCRIPT_FLAGS[name]:
                if flag in rest[:-1]:
                    nested(rest[rest.index(flag) + 1])
        elif name == "eval":
            nested(" ".join(rest))
        elif name == "ssh":
            host, remote_command = _ssh(rest)
            if host:
                if remote_command:
                    nested(remote_command, remote=host)
                elif stdin:
                    nested(stdin, remote=host)
        elif name == "kubectl" and "exec" in rest and "--" in rest:
            inner = rest[rest.index("--") + 1:]
            nested(" ".join(quote(word) for word in inner), remote="k8s")
        elif name == "find":
            for flag in ("-exec", "-execdir", "-ok", "-okdir"):
                start = 0
                while flag in rest[start:]:
                    start = rest.index(flag, start) + 1
                    stop = next((position for position in range(start, len(rest)) if rest[position] in (";", "+")),
                                len(rest))
                    nested(" ".join(quote(word) for word in rest[start:stop]))
                    start = stop
        elif name == "watch":
            inner = _options_end(rest, "n", 0)
            nested(" ".join(inner))
        elif name in ("cd", "pushd"):
            target = next((word for word in rest if not word.startswith("-") or word == "-"), "~")
            if target == "-" or not scope.cwd and not os.path.isabs(expand(target, scope.variables)):
                scope.cwd = ""
            else:
                moved = expand(target, scope.variables)
                scope.cwd = "" if "$" in moved else os.path.normpath(os.path.join(scope.cwd, moved))
        elif name in ("export", "declare", "local", "readonly", "typeset"):
            for word in rest:
                match = _ASSIGN.match(word)
                if match:
                    scope.variables[match.group(1)] = expand(match.group(2), scope.variables)
        return made
    return made


def _shell_script(rest: list) -> str:
    """The script of ``sh -c SCRIPT`` (flags may be bundled, as in ``bash -lc``), else ''."""
    index, wants = 0, False
    while index < len(rest):
        word = rest[index]
        if word.startswith(("-", "+")) and word not in ("-", "--") and not word.startswith("--"):
            if "c" in word[1:]:
                wants = True
            index += 2 if word in ("-o", "+o", "-O", "+O") else 1
            continue
        if word.startswith("--"):
            index += 1
            continue
        return word if wants else ""
    return ""


def _ssh(rest: list) -> tuple:
    """(host, command) of an ``ssh`` invocation."""
    index = 0
    while index < len(rest):
        word = rest[index]
        if word.startswith("-") and len(word) > 1:
            index += 2 if (len(word) == 2 and word[1] in _SSH_VALUED) else 1
            continue
        host = word.rsplit("@", 1)[-1]
        return host, " ".join(rest[index + 1:])
    return "", ""
