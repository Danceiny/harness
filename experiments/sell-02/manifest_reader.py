"""Read ORG-01 draft manifests offline, including on macOS Python 3.9."""

import json
import re

try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None


def loads(text):
    if tomllib is not None:
        return tomllib.loads(text)
    return draft_manifest(text)


def draft_manifest(text):
    """Only the two draft formats: [org], [[pack]], plain strings and string lists.

    Refuse extensions rather than guessing how new TOML syntax affects a binding.
    In particular, a header inside a multiline string must never count as a pack.
    """
    result = {}
    table = None
    for number, raw in enumerate(text.split("\n"), 1):
        line = raw.strip(" \t\r")
        if not line or line.startswith("#"):
            continue
        if line == "[org]" and not result:
            table = result["org"] = {}
            continue
        if line == "[[pack]]" and "org" in result:
            table = {}
            result.setdefault("pack", []).append(table)
            continue
        match = re.fullmatch(r'([A-Za-z0-9_-]+)[ \t]*=[ \t]*(.+)', line)
        if table is not None and match and match[1] not in table:
            value = match[2]
            # These drafts use the intersection of TOML and JSON. Reject
            # escapes, nested arrays and other values outside that subset.
            if "\\" not in value and "\x7f" not in value:
                parsed = json.loads(value)
                if isinstance(parsed, str) or (
                    isinstance(parsed, list) and all(isinstance(v, str) for v in parsed)
                ):
                    table[match[1]] = parsed
                    continue
        raise ValueError("Unsupported draft manifest at line %d. Use Python 3.11+ for full TOML." % number)
    return result
