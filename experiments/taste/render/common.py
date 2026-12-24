"""Shared helpers for Taste RSI T06 (#146): canonical JSON, digests, page normalization,
fixture loading and named errors.

Standard library only; Python 3.9 compatible. No network, no wall clock, no model calls.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402  (T01 validator: canonical JSON, private-data scan, T01 records)

FIXTURE_DIR = os.path.join(HERE, "fixture")
SAMPLES_DIR = os.path.join(HERE, "samples")
PLAN_PATH = os.path.join(HERE, "sampling_plan.json")
PROTOCOL_PATH = os.path.join(TASTE_DIR, "protocol.json")
STYLES_DIR = os.path.join(TASTE_DIR, "styles")

SCHEMA_SAMPLING = "harness.taste.render.sampling/v1"
SCHEMA_PLAN_RUN = "harness.taste.render.run/v1"
SCHEMA_DESCRIPTOR = "harness.taste.render.descriptor/v1"
SCHEMA_OBSERVATION = "harness.taste.render.observation/v1"
SCHEMA_PAGE_RECORD = "harness.taste.render.page_record/v1"
SCHEMA_DEDUP = "harness.taste.render.dedup/v1"
SCHEMA_BIAS = "harness.taste.render.bias/v1"
SCHEMA_CLUSTERS = "harness.taste.render.clusters/v1"
SCHEMA_COST = "harness.taste.render.cost/v1"
SCHEMA_REPORT = "harness.taste.render.report/v1"
SCHEMA_SAMPLE = "harness.taste.render.sample/v1"
SCHEMA_CHROME_EVIDENCE = "harness.taste.render.chrome_verification/v1"

# The five page-level classifications, in priority order.
CLASSES = (
    "full_page_glass",
    "partial_glass",
    "modal_local_glass",
    "css_only_not_rendered",
    "not_glass",
)
RENDER_STATUSES = ("ok", "failed", "skipped_unauthorized", "timeout")
SAMPLE_KINDS = ("fixed_panel", "rotating_new")
SAMPLE_ORIGINS = ("fixed_panel", "triggered_css", "random_control")

# Coverage rule (frozen in sampling_plan.json and repeated here as defaults).
FULL_PAGE_COVERAGE = 0.60
MODAL_MAX_COVERAGE = 0.60


class RenderError(Exception):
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
    """Canonical JSON: sorted keys, compact separators, UTF-8, ensure_ascii=False."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def canonical_bytes(obj):
    return canonical_json(obj).encode("utf-8")


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


# Shipped digest fields are the first 16 hex chars of the sha256: long enough to identify,
# short enough that the repository docs scan (regex over every shipped text file) stays fast.
DIGEST_LEN = 16


def short_digest(hex_digest):
    return hex_digest[:DIGEST_LEN]


def canonical_digest(obj):
    return sha256_hex(canonical_bytes(obj))


def canonical_short(obj):
    """First 16 hex chars of sha256(canonical JSON of obj)."""
    return canonical_digest(obj)[:DIGEST_LEN]


def url_digest(url):
    """Digest of a page URL (16 hex chars). Only the digest is kept; raw URLs never enter output."""
    return short_digest(sha256_hex(url.strip()))


def unknown(reason):
    return {"unknown": reason}


def is_unknown(value):
    return (
        isinstance(value, dict)
        and set(value.keys()) == {"unknown"}
        and isinstance(value.get("unknown"), str)
        and bool(value["unknown"].strip())
    )


def read_json(path):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except FileNotFoundError:
        raise RenderError("missing_file", "no such file: %s" % path)
    except ValueError as exc:
        raise RenderError("invalid_json", "%s: %s" % (path, exc))


def write_json(path, doc):
    """Deterministic pretty JSON (sorted keys, indent 2, trailing newline), atomically."""
    directory = os.path.dirname(os.path.abspath(path))
    if directory and not os.path.isdir(directory):
        os.makedirs(directory)
    text = json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)
    os.replace(tmp, path)


def plan_digest(path=None):
    """sha256 of canonical JSON of the frozen sampling plan with `plan_sha256` removed."""
    doc = read_json(path or PLAN_PATH)
    doc.pop("plan_sha256", None)
    return canonical_digest(doc)


def load_plan(path=None):
    """Load the frozen sampling plan and verify its recorded sha256. Returns (plan, digest)."""
    path = path or PLAN_PATH
    doc = read_json(path)
    if doc.get("schema") != SCHEMA_SAMPLING:
        raise RenderError("invalid_plan", "expected %s, got %r" % (SCHEMA_SAMPLING, doc.get("schema")))
    digest = plan_digest(path)
    if doc.get("plan_sha256") != digest:
        raise RenderError(
            "plan_sha256_mismatch",
            "sampling_plan.json recorded plan_sha256 %r != computed %s" % (doc.get("plan_sha256"), digest),
        )
    return doc, digest


def load_styles():
    """T01 frozen style records (glassmorphism, liquid-glass) via the T01 validator."""
    return taste.load_styles(STYLES_DIR)


def hydrate_page_record(record):
    """Validate the minimum shape of a page record before it enters accounting."""
    for field in ("page_id", "site_id", "period", "sample_kind", "sample_origin", "authorized",
                  "sampling_probability", "render_status", "rendered_at"):
        if field not in record:
            raise RenderError("invalid_page_record", "page record missing %r" % (field,))
    if record["sample_kind"] not in SAMPLE_KINDS:
        raise RenderError("invalid_page_record", "unknown sample_kind %r" % (record["sample_kind"],))
    if record["sample_origin"] not in SAMPLE_ORIGINS:
        raise RenderError("invalid_page_record", "unknown sample_origin %r" % (record["sample_origin"],))
    if record["render_status"] not in RENDER_STATUSES:
        raise RenderError("invalid_page_record", "unknown render_status %r" % (record["render_status"],))
    prob = record["sampling_probability"]
    if isinstance(prob, bool) or not isinstance(prob, (int, float)) or not (0 < prob <= 1):
        raise RenderError("invalid_sampling_probability", "sampling_probability must be in (0, 1]: %r" % (prob,))
    if record["render_status"] == "ok" and record["authorized"] is not True:
        raise RenderError("unauthorized_rendered", "page %s was rendered without authorization" % record["page_id"])
    if record["render_status"] == "skipped_unauthorized" and record["authorized"] is True:
        raise RenderError("invalid_page_record", "page %s is authorized but marked skipped_unauthorized" % record["page_id"])
    if record["render_status"] in ("failed", "timeout") and not record.get("failure_reason"):
        raise RenderError("invalid_page_record", "a failed render needs a failure_reason: %s" % record["page_id"])
    return record


def inclusion_weight(sampling_probability):
    """Horvitz-Thompson inclusion weight 1 / sampling_probability."""
    return 1.0 / float(sampling_probability)


_WS = re.compile(r"\s+")
_COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)


def normalize_html(html):
    """Page version input: comments removed, whitespace collapsed, trimmed."""
    text = _COMMENT.sub("", html or "")
    return _WS.sub(" ", text).strip()


def page_version(html):
    """Content version of a page: first 16 hex chars of sha256(normalized HTML)."""
    return short_digest(sha256_hex(normalize_html(html)))


def private_data_hits(value):
    """Reuse the T01 private-content scan (home paths, e-mails, secret-like key=value, URL creds)."""
    return taste.private_content_hits(value)


def scan_files(root, suffixes=(".json", ".md", ".html", ".py", ".sh")):
    """Sorted list of files under root ending with one of suffixes."""
    found = []
    for directory, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d != "__pycache__")
        for name in sorted(names):
            if name.endswith(suffixes):
                found.append(os.path.join(directory, name))
    return sorted(found)
