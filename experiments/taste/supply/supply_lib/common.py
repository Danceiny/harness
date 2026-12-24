"""Shared helpers and named refusals for the T04 supply experiment."""
from __future__ import annotations

import json
import os
import re
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
SUPPLY_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(SUPPLY_DIR)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)
import taste  # noqa: E402  (T01 canonical digest, protocol hash, style classifier, private-data scan)

SOURCES_SCHEMA = "harness.taste.supply.sources/v1"
SNAPSHOT_SCHEMA = "harness.taste.supply.snapshot/v1"
TABLE_SCHEMA = "harness.taste.supply.table/v1"
CHANGES_SCHEMA = "harness.taste.supply.changes/v1"
REPORT_SCHEMA = "harness.taste.supply.report/v1"
LEDGER_SCHEMA = "harness.taste.supply.ledger/v1"
CURSOR_SCHEMA = "harness.taste.supply.cursor/v1"
RAW_SCHEMA = "harness.taste.supply.raw/v1"

SUPPORTED_KINDS = ("npm_search", "npm_downloads_point", "wordpress_themes", "product_hunt_atom", "other")
TRACKS = ("supply", "downloads", "new_products")
ALLOWED_SCOPES = ("public_no_auth", "licensed", "curated_only", "not_allowed")
NO_MODEL_CLIENT_MODULES = ("open" + "ai", "anthro" + "pic", "google.generative" + "ai", "lite" + "llm", "trans" + "formers")

_EMAIL = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.[A-Za-z]{2,}\b")
_WS = re.compile(r"\s+")


class SupplyError(Exception):
    """A named refusal with an assertable code."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message

    def as_dict(self):
        return {"code": self.code, "message": self.message}


def utc_now_iso():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def now_fn(now):
    if now is None:
        return utc_now_iso
    if callable(now):
        return now
    text = str(now)
    taste.parse_instant(text)
    return lambda: text


def canonical_bytes(doc):
    return taste.canonical_bytes(doc)


def canonical_digest(doc):
    return taste.canonical_digest(doc)


def sha256_hex(data):
    return taste.sha256_hex(data)


def atomic_write_bytes(path, data):
    directory = os.path.dirname(path) or "."
    os.makedirs(directory, exist_ok=True)
    tmp = "%s.tmp.%d" % (path, os.getpid())
    with open(tmp, "wb") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    with open(tmp, "rb") as handle:
        written = handle.read()
    if written != data:
        os.unlink(tmp)
        raise SupplyError("atomic_write_mismatch", "%s: written bytes differ" % path)
    os.replace(tmp, path)
    return sha256_hex(data)


def atomic_write_json(path, doc):
    return atomic_write_bytes(path, canonical_bytes(doc))


def read_json(path, default=None):
    if not os.path.isfile(path):
        return default
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def portable_path(path):
    """Never write a machine-specific absolute path into a shipped report."""
    if not path:
        return path
    return path if not os.path.isabs(path) else os.path.basename(path)


def normalize_name(name):
    return re.sub(r"[^a-z0-9]+", "-", (name or "").lower()).strip("-")


def strip_url(url):
    """Repository/homepage URL reduced to host+path without scheme, .git, refs or query."""
    if not url:
        return ""
    text = str(url).strip().lower()
    text = re.sub(r"^(git\+)?(https?|git|ssh)://", "", text)
    text = re.sub(r"^git@([^:]+):", r"\1/", text)
    text = text.split("#")[0].split("?")[0]
    text = re.sub(r"\.git$", "", text)
    return text.rstrip("/")


def digest_text(text, limit=180):
    """Short sanitized description digest: whitespace collapsed, e-mails redacted, truncated,
    then sha256. The source text is never stored; no e-mail address can leak."""
    clean = _WS.sub(" ", (text or "").strip())
    clean = _EMAIL.sub("<email_redacted>", clean)
    if len(clean) > limit:
        clean = clean[:limit].rstrip() + "…"
    return {"sha256": sha256_hex(clean.encode("utf-8")), "chars": len(clean)}
