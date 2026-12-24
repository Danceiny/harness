#!/usr/bin/env python3
"""Taste RSI T07 (#147): frozen trend protocol loading, instants, freshness and small helpers.

Standard library only, Python 3.9 compatible, no network, no wall clock.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
PROTOCOL_PATH = os.path.join(HERE, "trend_protocol.json")
TASTE_DIR = os.path.dirname(HERE)

JUDGMENT_SCHEMA = "harness.taste.trend/v1"
TRACE_SCHEMA = "harness.taste.trend.trace/v1"
SAMPLE_SCHEMA = "harness.taste.trend.sample/v1"
REPLAY_SCHEMA = "harness.taste.trend.replay/v1"

DIMENSIONS = (
    "stock",
    "new",
    "momentum",
    "demand",
    "recognition",
    "exposure",
    "fatigue",
    "templating",
    "differentiation",
)
STAGE_VALUES = ("unknown", "emerging", "growing", "mainstream", "saturated", "declining", "reviving")
FATIGUE_VALUES = ("unknown", "none_observed", "leads_only", "elevated")
GROWTH_VALUES = ("meaningful_growth", "reported_not_trend", "unknown")
CELL_STATUSES = ("rising", "flat", "falling", "unknown", "insufficient", "stale")

INSTANT_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$")
DAY_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
WINDOW_RE = re.compile(r"^(\d{4})-(\d{4})$")


class TrendError(Exception):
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


def canonical_digest(obj):
    return hashlib.sha256(canonical_json(obj).encode("utf-8")).hexdigest()


def unknown(reason):
    return {"unknown": reason}


def is_unknown(value):
    return (
        isinstance(value, dict)
        and set(value.keys()) == {"unknown"}
        and isinstance(value.get("unknown"), str)
        and bool(value["unknown"].strip())
    )


def as_number(value):
    """Return a float for a finite number, else None (bools are not numbers)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def parse_instant(value, where=None):
    """Parse an RFC 3339 instant with offset into an aware UTC datetime; TrendError otherwise."""
    if not isinstance(value, str) or not INSTANT_RE.match(value):
        raise TrendError("invalid_instant", "not an RFC 3339 instant with offset: %r" % (value,), where)
    text = value.replace("Z", "+00:00")
    if "." in text:
        head, tail = text.split(".", 1)
        frac, offset = tail, ""
        for sep in ("+", "-"):
            if sep in tail:
                frac, offset = tail.rsplit(sep, 1)
                offset = sep + offset
                break
        text = head + "." + (frac + "000000")[:6] + offset
    dt = datetime.fromisoformat(text)
    if dt.tzinfo is None:
        raise TrendError("invalid_instant", "instant lacks an offset: %r" % (value,), where)
    return dt.astimezone(timezone.utc)


def parse_day(value, where=None):
    """A YYYY-MM-DD day as a UTC instant at 00:00:00Z."""
    if not isinstance(value, str) or not DAY_RE.match(value):
        raise TrendError("invalid_instant", "not a YYYY-MM-DD day: %r" % (value,), where)
    return parse_instant(value + "T00:00:00Z", where)


def window_years(window, where=None):
    """'2024-2026' -> (2024, 2026); invalid -> TrendError(invalid_key)."""
    if not isinstance(window, str):
        raise TrendError("invalid_key", "window must be 'YYYY-YYYY': %r" % (window,), where)
    m = WINDOW_RE.match(window)
    if not m:
        raise TrendError("invalid_key", "window must be 'YYYY-YYYY': %r" % (window,), where)
    start, end = int(m.group(1)), int(m.group(2))
    if end < start:
        raise TrendError("invalid_key", "window end before start: %r" % (window,), where)
    return start, end


def protocol_path():
    return PROTOCOL_PATH


def protocol_sha256(path=None):
    """sha256 of canonical JSON with `trend_protocol_sha256` removed."""
    doc = json.load(open(path or PROTOCOL_PATH, encoding="utf-8"))
    doc.pop("trend_protocol_sha256", None)
    return canonical_digest(doc)


def load_protocol(path=None, check=True):
    """Load trend_protocol.json; when check, verify the frozen sha256 (TrendError)."""
    doc = json.load(open(path or PROTOCOL_PATH, encoding="utf-8"))
    if check:
        recorded = doc.get("trend_protocol_sha256")
        actual = protocol_sha256(path)
        if recorded != actual:
            raise TrendError(
                "protocol_hash_mismatch",
                "trend_protocol_sha256 %r does not match the content sha256 %r" % (recorded, actual),
            )
    return doc


def ttl_for(metric, protocol, declared=None, source_max_age=None):
    """Freshness TTL in seconds for one signal.

    Order: the signal's own freshness_ttl_seconds, then ttl_overrides[metric], then the T01
    source record cache_freshness.max_age_seconds supplied on the signal, then the protocol default.
    """
    if declared is not None:
        return float(declared)
    overrides = protocol.get("freshness", {}).get("ttl_overrides", {})
    if metric in overrides:
        return float(overrides[metric])
    if source_max_age is not None:
        return float(source_max_age)
    return float(protocol.get("freshness", {}).get("default_max_age_seconds", 604800))


def freshness_of(collected_at, now, ttl_seconds):
    """{collected_at, age_seconds, stale, ttl_seconds} for one signal at `now`."""
    collected = parse_instant(collected_at)
    age = (now - collected).total_seconds()
    return {
        "collected_at": collected_at,
        "age_seconds": age,
        "stale": age > ttl_seconds,
        "ttl_seconds": ttl_seconds,
    }
