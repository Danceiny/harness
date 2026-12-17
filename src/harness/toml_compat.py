"""Read TOML with the standard library only.

Python 3.11+ ships ``tomllib``. On 3.9 and 3.10 a small parser below reads the
subset this project writes: tables, arrays of tables, dotted keys, basic and
literal strings (single and multi-line), integers, floats, booleans, arrays and
inline tables. Dates are not supported; write them as strings.

``HARNESS_FORCE_MINITOML=1`` forces the small parser, so the test suite can
hold it to the same answers as ``tomllib`` on every shipped file.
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


def loads(text: str) -> dict:
    if _tomllib is not None and not os.environ.get("HARNESS_FORCE_MINITOML"):
        try:
            return _tomllib.loads(text)
        except _tomllib.TOMLDecodeError as exc:
            raise TomlError(str(exc)) from None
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


def format_table(header: str, values: dict, array: bool = False) -> str:
    """One ``[header]`` (or ``[[header]]``) block with scalar/list values."""
    opening = "[[%s]]" % header if array else "[%s]" % header
    lines = [opening]
    for key, value in values.items():
        if value is None:
            continue
        lines.append("%s = %s" % (key, format_value(value)))
    return "\n".join(lines) + "\n"


def _quote(text: str) -> str:
    # Plain text gets ordinary double quotes. A literal string keeps regexes and
    # Windows paths readable, so it is used when the text has a backslash or a
    # double quote and nothing a literal string cannot hold.
    plain = not any(char in text for char in "'\n\r\t") and all(ord(char) >= 0x20 for char in text)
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
        elif ord(char) < 0x20:
            out.append("\\u%04x" % ord(char))
        else:
            out.append(char)
    out.append('"')
    return "".join(out)


# --- the small parser --------------------------------------------------------

_BARE_KEY = re.compile(r"[A-Za-z0-9_-]+")
_NUMBER = re.compile(r"[+-]?(?:\d[\d_]*)(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?")
_ESCAPES = {"b": "\b", "t": "\t", "n": "\n", "f": "\f", "r": "\r", '"': '"', "\\": "\\"}


class _MiniParser:
    def __init__(self, text: str):
        self.s = text.replace("\r\n", "\n")
        self.i = 0
        self.n = len(self.s)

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
            self.i = self.n if end < 0 else end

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
                self._skip_inline_ws()
                if not self.s.startswith("]]", self.i):
                    self._fail("expected ]]")
                self.i += 2
                parent = self._descend(root, keys[:-1])
                bucket = parent.setdefault(keys[-1], [])
                if not isinstance(bucket, list):
                    self._fail("%s is not an array of tables" % keys[-1])
                current = {}
                bucket.append(current)
                self._end_of_line()
            elif self._peek() == "[":
                self.i += 1
                keys = self._key_path()
                self._skip_inline_ws()
                if self._peek() != "]":
                    self._fail("expected ]")
                self.i += 1
                current = self._descend(root, keys)
                self._end_of_line()
            else:
                keys = self._key_path()
                self._skip_inline_ws()
                if self._peek() != "=":
                    self._fail("expected =")
                self.i += 1
                self._skip_inline_ws()
                value = self._value()
                target = self._descend(current, keys[:-1])
                if keys[-1] in target:
                    self._fail("duplicate key %s" % keys[-1])
                target[keys[-1]] = value
                self._end_of_line()

    def _descend(self, table: dict, keys) -> dict:
        for key in keys:
            nxt = table.get(key)
            if nxt is None:
                nxt = {}
                table[key] = nxt
            elif isinstance(nxt, list):
                if not nxt or not isinstance(nxt[-1], dict):
                    self._fail("%s is not a table" % key)
                nxt = nxt[-1]
            elif not isinstance(nxt, dict):
                self._fail("%s is not a table" % key)
            table = nxt
        return table

    def _key_path(self):
        keys = []
        while True:
            self._skip_inline_ws()
            char = self._peek()
            if char == '"':
                keys.append(self._basic_string())
            elif char == "'":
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
        if char == '"':
            if self.s.startswith('"""', self.i):
                return self._multiline('"""', basic=True)
            return self._basic_string()
        if char == "'":
            if self.s.startswith("'''", self.i):
                return self._multiline("'''", basic=False)
            return self._literal_string()
        if char == "[":
            return self._array()
        if char == "{":
            return self._inline_table()
        if self.s.startswith("true", self.i):
            self.i += 4
            return True
        if self.s.startswith("false", self.i):
            self.i += 5
            return False
        match = _NUMBER.match(self.s, self.i)
        if match and match.group(0):
            text = match.group(0)
            self.i = match.end()
            # A date such as 2026-01-01 starts like a number: refuse it rather
            # than return 2026.
            if self._peek() and self._peek() not in " \t\n,]}#":
                self._fail("unsupported value (write dates as strings)")
            clean = text.replace("_", "")
            if any(mark in clean for mark in ".eE"):
                return float(clean)
            return int(clean)
        self._fail("unsupported value")

    def _basic_string(self) -> str:
        self.i += 1  # opening quote
        out = []
        while True:
            if self.i >= self.n or self.s[self.i] == "\n":
                self._fail("unterminated string")
            char = self.s[self.i]
            if char == '"':
                self.i += 1
                return "".join(out)
            if char == "\\":
                out.append(self._escape())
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
            self.i += 1 + width
            return chr(int(digits, 16))
        self._fail("bad escape \\%s" % char)

    def _literal_string(self) -> str:
        end = self.s.find("'", self.i + 1)
        newline = self.s.find("\n", self.i + 1)
        if end < 0 or (0 <= newline < end):
            self._fail("unterminated string")
        text = self.s[self.i + 1:end]
        self.i = end + 1
        return text

    def _multiline(self, quote: str, basic: bool) -> str:
        self.i += 3
        if self._peek() == "\n":  # a newline right after the opening is trimmed
            self.i += 1
        out = []
        while True:
            if self.i >= self.n:
                self._fail("unterminated multi-line string")
            if self.s.startswith(quote, self.i):
                self.i += 3
                return "".join(out)
            char = self.s[self.i]
            if basic and char == "\\":
                if self.s[self.i + 1:self.i + 2] == "\n":  # line-ending backslash
                    self.i += 2
                    while self.i < self.n and self.s[self.i] in " \t\n":
                        self.i += 1
                else:
                    out.append(self._escape())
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
            return table
        while True:
            keys = self._key_path()
            if self._peek() != "=":
                self._fail("expected = in inline table")
            self.i += 1
            self._skip_inline_ws()
            value = self._value()
            target = self._descend(table, keys[:-1])
            target[keys[-1]] = value
            self._skip_inline_ws()
            if self._peek() == ",":
                self.i += 1
                continue
            if self._peek() == "}":
                self.i += 1
                return table
            self._fail("expected , or } in inline table")
