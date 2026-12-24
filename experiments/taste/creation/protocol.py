#!/usr/bin/env python3
"""Taste RSI T11 (#151): frozen creation protocol loading and hashing.

Standard library only, Python 3.9 compatible, offline (no network, no model calls, no wall
clock, never the real ~/.harness).

The protocol is frozen in `protocol.json`; `protocol_sha256` is the sha256 of the canonical JSON
(keys sorted, compact separators, UTF-8) of the protocol with `protocol_sha256` removed. Editing
any frozen rule changes the hash and `load_protocol(check=True)` refuses.
"""
from __future__ import annotations

import hashlib
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
PROTOCOL_PATH = os.path.join(HERE, "protocol.json")
PROTOCOL_SCHEMA = "harness.taste.creation.protocol/v1"


class CreationError(Exception):
    """A named refusal: `code` is a stable, assertable error code."""

    def __init__(self, code, message, where=None):
        super().__init__(message)
        self.code = code
        self.message = message
        self.where = where

    def as_dict(self):
        out = {"code": self.code, "message": self.message}
        if self.where:
            out["where"] = self.where
        return out


def canonical_json(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def canonical_bytes(obj):
    return canonical_json(obj).encode("utf-8")


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def canonical_digest(obj):
    return sha256_hex(canonical_bytes(obj))


def load_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def file_sha256(path):
    """sha256 of a file's bytes (used for frozen input manifests)."""
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def protocol_sha256(path=None):
    """sha256 of the canonical JSON of protocol.json with `protocol_sha256` removed."""
    doc = load_json(path or PROTOCOL_PATH)
    doc.pop("protocol_sha256", None)
    return canonical_digest(doc)


def load_protocol(path=None, check=True):
    path = path or PROTOCOL_PATH
    doc = load_json(path)
    if doc.get("schema") != PROTOCOL_SCHEMA:
        raise CreationError("invalid_schema", "not a creation protocol: %r" % (doc.get("schema"),))
    if check:
        computed = protocol_sha256(path)
        if doc.get("protocol_sha256") != computed:
            raise CreationError(
                "protocol_mismatch",
                "recorded protocol_sha256 %s != computed %s" % (doc.get("protocol_sha256"), computed),
            )
    return doc


def unknown(reason):
    return {"unknown": reason}


def is_unknown(value):
    return isinstance(value, dict) and set(value.keys()) == {"unknown"}
