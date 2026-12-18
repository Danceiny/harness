"""Read TOML with the standard library only.

Python 3.11+ ships ``tomllib``. On 3.9 and 3.10 a small parser below reads the
TOML 1.0 a configuration file needs: tables, arrays of tables, dotted keys,
basic and literal strings (single and multi-line), integers in every base,
floats, booleans, arrays and inline tables. Dates and times are the one thing
it does not read; write them as strings.

It is as strict as ``tomllib``: a file that loads on 3.9 must load on 3.13, and
the other way round. ``HARNESS_FORCE_MINITOML=1`` forces the small parser, so
the test suite can hold it to the same answers as ``tomllib``.

Python 3.15's ``tomllib`` reads TOML 1.1, which 3.9 to 3.14 refuse. Where it
does, the small parser checks the file as well, so that what one engineer's
machine reads, every other machine reads too: a team shares its project file.
"""
from __future__ import annotations

import os
import re

try:  # Python >= 3.11
    import tomllib as _tomllib
except ImportError:  # pragma: no cover - exercised on 3.9/3.10
    _tomllib = None


class TomlError(ValueError):
    """The text is not valid TOML (or uses a feature the small parser lacks)."""


def _reads_toml_1_1() -> bool:
    """Whether this ``tomllib`` reads TOML 1.1 (Python 3.15 does): it then takes what older ones refuse."""
    try:
        _tomllib.loads("a = {b = 1,}")
    except _tomllib.TOMLDecodeError:
        return False
    return True


_TOMLLIB_READS_1_1 = _tomllib is not None and _reads_toml_1_1()


def loads(text: str) -> dict:
    if _tomllib is not None and not os.environ.get("HARNESS_FORCE_MINITOML"):
        try:
            data = _tomllib.loads(text)
        except _tomllib.TOMLDecodeError as exc:
            raise TomlError(str(exc)) from None
        if _TOMLLIB_READS_1_1:
            try:
                _MiniParser(text, check_only=True).parse()
            except TomlError as exc:
                raise TomlError("%s (TOML 1.1, which Python 3.14 and older cannot read: write it the TOML 1.0 way, "
                                "so that the file reads on every machine)" % exc) from None
        return data
    return _MiniParser(text).parse()


def load(path) -> dict:
    with open(path, "r", encoding="utf-8") as handle:
        return loads(handle.read())


# --- writer (the few shapes harness itself emits) ---------------------------

def format_value(value) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return repr(value)
    if isinstance(value, str):
        return _quote(value)
    if isinstance(value, (list, tuple)):
        return "[" + ", ".join(format_value(item) for item in value) + "]"
    raise TypeError("cannot write %r as TOML" % type(value).__name__)


def format_key(key: str) -> str:
    """A key as TOML writes it: bare when it can be, quoted when it holds a dot, a space or anything else."""
    return key if _BARE_KEY.fullmatch(key) else _quote(key)


def format_table(header, values: dict, array: bool = False) -> str:
    """One ``[header]`` (or ``[[header]]``) block with scalar/list values.

    ``header`` is a dotted path of plain keys (``"dod.item"``), or a list of parts
    when a part may itself hold a dot or a space (``["tools", "db.migrate"]``).
    """
    if isinstance(header, (list, tuple)):
        header = ".".join(format_key(str(part)) for part in header)
    opening = "[[%s]]" % header if array else "[%s]" % header
    lines = [opening]
    for key, value in values.items():
        if value is None:
            continue
        lines.append("%s = %s" % (format_key(str(key)), format_value(value)))
    return "\n".join(lines) + "\n"


def _is_control(char: str) -> bool:
    """A character TOML does not allow raw inside a string or a comment (the tab aside)."""
    code = ord(char)
    return code < 0x20 or code == 0x7F


def _quote(text: str) -> str:
    # Plain text gets ordinary double quotes. A literal string keeps regexes and
    # Windows paths readable, so it is used when the text has a backslash or a
    # double quote and nothing a literal string cannot hold.
    plain = "'" not in text and not any(_is_control(char) for char in text)
    if plain and ("\\" in text or '"' in text):
        return "'" + text + "'"
    out = ['"']
    for char in text:
        if char == '"':
            out.append('\\"')
        elif char == "\\":
            out.append("\\\\")
        elif char == "\n":
            out.append("\\n")
        elif char == "\r":
            out.append("\\r")
        elif char == "\t":
            out.append("\\t")
        elif _is_control(char):
            out.append("\\u%04x" % ord(char))
        else:
            out.append(char)
    out.append('"')
    return "".join(out)


# --- the small parser --------------------------------------------------------

_BARE_KEY = re.compile(r"[A-Za-z0-9_-]+")
_NUMBER = re.compile(r"""
      (?P<hex>0x[0-9A-Fa-f](?:_?[0-9A-Fa-f])*)
    | (?P<oct>0o[0-7](?:_?[0-7])*)
    | (?P<bin>0b[01](?:_?[01])*)
    | (?P<special>[+-]?(?:inf|nan))
    | (?P<dec>[+-]?(?:0|[1-9](?:_?\d)*)(?P<frac>\.\d(?:_?\d)*)?(?P<exp>[eE][+-]?\d(?:_?\d)*)?)
""", re.VERBOSE)
# A date or time as TOML 1.0 writes it (seconds required), for checking a file's syntax only.
_DATE_TIME = re.compile(r"""
      \d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01])
      (?:[Tt\ ](?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d+)?(?:[Zz]|[+-](?:[01]\d|2[0-3]):[0-5]\d)?)?
    | (?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d+)?
""", re.VERBOSE)
_ESCAPES = {"b": "\b", "t": "\t", "n": "\n", "f": "\f", "r": "\r", '"': '"', "\\": "\\"}
_AFTER_VALUE = " \t\n,]}#"
_DOUBLE, _SINGLE = '"', "'"


class _MiniParser:
    def __init__(self, text: str, check_only: bool = False):
        self.s = text.replace("\r\n", "\n")
        self.i = 0
        self.n = len(self.s)
        # Checking the syntax only, for a tomllib that read the values: a TOML 1.0 date or time passes, as text.
        self._check_only = check_only
        # What a later line may not do to a table, by identity of the table:
        self._declared = set()      # opened with a [header]: not opened again, not extended by a dotted key
        self._dotted = set()        # made by a dotted key: a [header] may not open it
        self._inline = set()        # written as { ... }: complete as written
        self._table_arrays = set()  # lists made by [[header]]; any other array is a plain value

    # -- errors and cursor helpers
    def _fail(self, message: str):
        line = self.s.count("\n", 0, self.i) + 1
        raise TomlError("line %d: %s" % (line, message))

    def _peek(self) -> str:
        return self.s[self.i] if self.i < self.n else ""

    def _skip_inline_ws(self):
        while self.i < self.n and self.s[self.i] in " \t":
            self.i += 1

    def _skip_comment(self):
        if self._peek() == "#":
            end = self.s.find("\n", self.i)
            end = self.n if end < 0 else end
            for offset in range(self.i, end):
                if _is_control(self.s[offset]) and self.s[offset] != "\t":
                    self.i = offset
                    self._fail("control character in a comment")
            self.i = end

    def _skip_blank(self):
        """Whitespace, newlines and comments between statements or array items."""
        while self.i < self.n:
            char = self.s[self.i]
            if char in " \t\n":
                self.i += 1
            elif char == "#":
                self._skip_comment()
            else:
                break

    def _end_of_line(self):
        self._skip_inline_ws()
        self._skip_comment()
        if self.i < self.n:
            if self.s[self.i] != "\n":
                self._fail("unexpected text after value")
            self.i += 1

    # -- document
    def parse(self) -> dict:
        root: dict = {}
        current = root
        while True:
            self._skip_blank()
            if self.i >= self.n:
                return root
            if self.s.startswith("[[", self.i):
                self.i += 2
                keys = self._key_path()
                if not self.s.startswith("]]", self.i):
                    self._fail("expected ]]")
                self.i += 2
                parent = self._descend(root, keys[:-1])
                bucket = parent.get(keys[-1])
                if bucket is None:
                    bucket = parent[keys[-1]] = []
                    self._table_arrays.add(id(bucket))
                elif not isinstance(bucket, list) or id(bucket) not in self._table_arrays:
                    self._fail("%s is not an array of tables" % keys[-1])
                current = {}
                bucket.append(current)
                self._end_of_line()
            elif self._peek() == "[":
                self.i += 1
                keys = self._key_path()
                if self._peek() != "]":
                    self._fail("expected ]")
                self.i += 1
                parent = self._descend(root, keys[:-1])
                current = parent.get(keys[-1])
                if current is None:
                    current = parent[keys[-1]] = {}
                elif not isinstance(current, dict):
                    self._fail("%s is already defined, and is not a table" % keys[-1])
                elif id(current) in self._declared:
                    self._fail("table [%s] is declared twice" % ".".join(keys))
                elif id(current) in self._dotted or id(current) in self._inline:
                    self._fail("table [%s] is already defined by a dotted key or an inline table" % ".".join(keys))
                self._declared.add(id(current))
                self._end_of_line()
            else:
                keys = self._key_path()
                if self._peek() != "=":
                    self._fail("expected =")
                self.i += 1
                self._skip_inline_ws()
                value = self._value()
                target = self._descend(current, keys[:-1], dotted=True)
                if keys[-1] in target:
                    self._fail("duplicate key %s" % keys[-1])
                target[keys[-1]] = value
                self._end_of_line()

    def _descend(self, table: dict, keys, dotted: bool = False) -> dict:
        """Walk (and create) the tables on the way to a key.

        ``dotted`` is the walk of ``a.b.c = 1``; otherwise it is the walk of a
        ``[a.b.c]`` header, which may pass through the last element of an array
        of tables.
        """
        for key in keys:
            nxt = table.get(key)
            if nxt is None:
                nxt = table[key] = {}
                if dotted:
                    self._dotted.add(id(nxt))
            elif isinstance(nxt, list):
                if dotted or id(nxt) not in self._table_arrays:
                    self._fail("%s is not a table" % key)
                nxt = nxt[-1]
            elif not isinstance(nxt, dict):
                self._fail("%s is not a table" % key)
            elif id(nxt) in self._inline:
                self._fail("%s is an inline table: it is complete as written" % key)
            elif dotted and id(nxt) in self._declared:
                self._fail("%s is already defined as a [table]" % key)
            table = nxt
        return table

    def _key_path(self):
        keys = []
        while True:
            self._skip_inline_ws()
            char = self._peek()
            if char == _DOUBLE:
                keys.append(self._basic_string())
            elif char == _SINGLE:
                keys.append(self._literal_string())
            else:
                match = _BARE_KEY.match(self.s, self.i)
                if not match:
                    self._fail("expected a key")
                keys.append(match.group(0))
                self.i = match.end()
            self._skip_inline_ws()
            if self._peek() == ".":
                self.i += 1
                continue
            return keys

    # -- values
    def _value(self):
        char = self._peek()
        if char == _DOUBLE:
            if self.s.startswith(_DOUBLE * 3, self.i):
                return self._multiline(_DOUBLE)
            return self._basic_string()
        if char == _SINGLE:
            if self.s.startswith(_SINGLE * 3, self.i):
                return self._multiline(_SINGLE)
            return self._literal_string()
        if char == "[":
            return self._array()
        if char == "{":
            return self._inline_table()
        for word, value in (("true", True), ("false", False)):
            if self.s.startswith(word, self.i):
                self.i += len(word)
                self._require_end_of_value("unsupported value")
                return value
        if self._check_only:
            match = _DATE_TIME.match(self.s, self.i)
            if match:
                self.i = match.end()
                self._require_end_of_value("unsupported value")
                return match.group(0)
        match = _NUMBER.match(self.s, self.i)
        if not match:
            self._fail("unsupported value")
        text = match.group(0)
        self.i = match.end()
        if self._peek().isdigit() and text.lstrip("+-") == "0":
            self._fail("a number cannot have leading zeros")
        # A date such as 2026-01-01 starts like a number: refuse it rather than return 2026.
        self._require_end_of_value("unsupported value (write dates and times as strings)")
        clean = text.replace("_", "")
        if match.group("hex"):
            return int(clean, 16)
        if match.group("oct"):
            return int(clean, 8)
        if match.group("bin"):
            return int(clean, 2)
        if match.group("special") or match.group("frac") or match.group("exp"):
            return float(clean)
        return int(clean)

    def _require_end_of_value(self, message: str):
        if self._peek() and self._peek() not in _AFTER_VALUE:
            self._fail(message)

    def _basic_string(self) -> str:
        self.i += 1  # opening quote
        out = []
        while True:
            if self.i >= self.n or self.s[self.i] == "\n":
                self._fail("unterminated string")
            char = self.s[self.i]
            if char == _DOUBLE:
                self.i += 1
                return "".join(out)
            if char == "\\":
                out.append(self._escape())
            elif _is_control(char) and char != "\t":
                self._fail("control character in a string (write it as an escape)")
            else:
                out.append(char)
                self.i += 1

    def _escape(self) -> str:
        self.i += 1  # backslash
        char = self._peek()
        if char in _ESCAPES:
            self.i += 1
            return _ESCAPES[char]
        if char in ("u", "U"):
            width = 4 if char == "u" else 8
            digits = self.s[self.i + 1:self.i + 1 + width]
            if len(digits) != width or not re.fullmatch(r"[0-9A-Fa-f]+", digits):
                self._fail("bad unicode escape")
            code = int(digits, 16)
            if code > 0x10FFFF or 0xD800 <= code <= 0xDFFF:
                self._fail("escape \\%s%s is not a character" % (char, digits))
            self.i += 1 + width
            return chr(code)
        self._fail("bad escape \\%s" % char)

    def _literal_string(self) -> str:
        end = self.s.find(_SINGLE, self.i + 1)
        newline = self.s.find("\n", self.i + 1)
        if end < 0 or (0 <= newline < end):
            self._fail("unterminated string")
        text = self.s[self.i + 1:end]
        if any(_is_control(char) and char != "\t" for char in text):
            self._fail("control character in a string")
        self.i = end + 1
        return text

    def _multiline(self, quote: str) -> str:
        basic = quote == _DOUBLE
        self.i += 3
        if self._peek() == "\n":  # a newline right after the opening is trimmed
            self.i += 1
        out = []
        while True:
            if self.i >= self.n:
                self._fail("unterminated multi-line string")
            char = self.s[self.i]
            if char == quote:
                run = 1
                while run < 5 and self.s[self.i + run:self.i + run + 1] == quote:
                    run += 1
                self.i += run
                if run >= 3:
                    # One or two quotes right before the closing delimiter belong to the string.
                    out.append(quote * (run - 3))
                    return "".join(out)
                out.append(quote * run)
            elif basic and char == "\\":
                rest = self.i + 1
                while rest < self.n and self.s[rest] in " \t":
                    rest += 1
                if rest < self.n and self.s[rest] == "\n":
                    # A line-ending backslash: the text continues at the next visible character.
                    self.i = rest
                    while self.i < self.n and self.s[self.i] in " \t\n":
                        self.i += 1
                else:
                    out.append(self._escape())
            elif _is_control(char) and char not in "\t\n":
                self._fail("control character in a string")
            else:
                out.append(char)
                self.i += 1

    def _array(self) -> list:
        self.i += 1
        items = []
        while True:
            self._skip_blank()
            if self._peek() == "]":
                self.i += 1
                return items
            items.append(self._value())
            self._skip_blank()
            if self._peek() == ",":
                self.i += 1
            elif self._peek() != "]":
                self._fail("expected , or ] in array")

    def _inline_table(self) -> dict:
        self.i += 1
        table: dict = {}
        self._skip_inline_ws()
        if self._peek() == "}":
            self.i += 1
            self._inline.add(id(table))
            return table
        while True:
            keys = self._key_path()
            if self._peek() != "=":
                self._fail("expected = in inline table")
            self.i += 1
            self._skip_inline_ws()
            value = self._value()
            target = self._descend(table, keys[:-1], dotted=True)
            if keys[-1] in target:
                self._fail("duplicate key %s" % keys[-1])
            target[keys[-1]] = value
            self._skip_inline_ws()
            if self._peek() == ",":
                self.i += 1
                continue
            if self._peek() == "}":
                self.i += 1
                self._seal(table)
                return table
            self._fail("expected , or } in inline table")

    def _seal(self, table: dict):
        self._inline.add(id(table))
        for value in table.values():
            if isinstance(value, dict):
                self._seal(value)
