"""VER-01 (#157) shared helpers: canonical JSON, SHA-256 and feedback-content normalization.

Standard library only. No wall clock, no network, no randomness outside fixed seeds.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import tempfile

TRAILING_PUNCTUATION = "。.!！?？;；"


def canonical(value):
    """A stable JSON text for hashing: sorted keys, no insignificant whitespace."""
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def sha256_text(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def sha256_json(value):
    return sha256_text(canonical(value))


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def normalize_content(text):
    """Normalize feedback content so repeated reports of the same feedback share a digest.

    Lowercase, collapse whitespace, and drop trailing sentence punctuation. The wording itself is
    not changed: two differently worded reports of the same complaint do not collapse
    (see the limits in README.md).
    """
    if not isinstance(text, str):
        raise ValueError("feedback content must be a string")
    text = re.sub(r"\s+", " ", text.strip().lower())
    return text.rstrip(TRAILING_PUNCTUATION).rstrip()


def content_digest(text):
    """The digest of normalized feedback content (used in the dedupe key)."""
    return sha256_text(normalize_content(text))


def write_json_atomic(path, value):
    """Write JSON by renaming a sibling temporary file into place, never a truncated target."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
    fd, temp = tempfile.mkstemp(prefix=".%s." % path.name, suffix=".tmp", dir=str(path.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(text)
        os.chmod(temp, 0o644)
        os.replace(temp, str(path))
    except BaseException:
        try:
            os.unlink(temp)
        except OSError:
            pass
        raise


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))
