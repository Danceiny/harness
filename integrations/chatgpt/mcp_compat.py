"""The supported mcp Python SDK range for the read server's tests, and a clear refusal.

The server itself (server.py) imports only the standard library. test_mcp.py and SDK-based
clients use the official ``mcp`` package; versions outside the range below fail in confusing
ways, so the range is stated once here and checked before anything else runs.
"""
from __future__ import annotations

import importlib.metadata
import re
import sys

SUPPORTED = ">=1.21.1,<2"
PINNED = "1.30.0"
REQUIREMENTS = "requirements-test.txt"
_MIN = (1, 21, 1)
_MAX = (2, 0, 0)  # exclusive
_RELEASE = re.compile(r"^(\d+)\.(\d+)(?:\.(\d+))?$")


def parse(version):
    """(major, minor, patch) for a final release string, else None (pre-releases unsupported)."""
    if not isinstance(version, str):
        return None
    match = _RELEASE.match(version.strip())
    if match is None:
        return None
    return tuple(int(part or 0) for part in match.groups())


def supported(version):
    parsed = parse(version)
    return parsed is not None and _MIN <= parsed < _MAX


def problem(version):
    """Why `version` (an installed version, or None when missing) cannot be used, or None."""
    install = f"python3 -m pip install -r integrations/chatgpt/{REQUIREMENTS}"
    if version is None:
        return (
            f"mcp is not installed. The MCP server tests need mcp {SUPPORTED} "
            f"(CI pins {PINNED}). Install it with: {install}"
        )
    if supported(version):
        return None
    return (
        f"mcp {version} is outside the supported range {SUPPORTED} "
        f"(CI pins {PINNED}). Install a supported version with: {install}"
    )


def installed():
    try:
        return importlib.metadata.version("mcp")
    except importlib.metadata.PackageNotFoundError:
        return None


def require():
    """Return the installed version when supported; otherwise print why and exit 2."""
    version = installed()
    message = problem(version)
    if message:
        print(f"test_mcp.py: {message}", file=sys.stderr)
        raise SystemExit(2)
    return version
